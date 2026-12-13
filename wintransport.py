"""Window-only Windows Graphics Capture; message-based input, no cursor moves."""
import ctypes as ct
from ctypes import wintypes as wt
import threading, time, os
import win32gui as g
import win32con as con
import win32process as proc
import psutil
from windows_capture import WindowsCapture


def enable_dpi():
    try: ct.windll.user32.SetProcessDpiAwarenessContext(ct.c_void_p(-4))
    except Exception: pass


def pid(hwnd): return proc.GetWindowThreadProcessId(hwnd)[1]


def is_ld(hwnd):
    try:
        p=psutil.Process(pid(hwnd)); name=p.name().lower(); path=p.exe().lower()
        return name in ('dnplayer.exe','ldplayer.exe','ldplayer14.exe','ldplayer9.exe') or 'ldplayer' in path and ('player' in name or 'ld' in name)
    except (psutil.Error, OSError, RuntimeError): return False


def windows():
    result=[]
    def each(h,_):
        if g.IsWindowVisible(h) and g.GetWindowText(h) and is_ld(h):
            result.append(f'0x{h:X} | {g.GetWindowText(h)}')
        return True
    g.EnumWindows(each,None)
    return result


def child_windows(root):
    result=['Auto (окно под точкой)',f'0x{root:X} | Основное окно']
    def each(h,_):
        if g.IsWindowVisible(h):
            l,t,r,b=g.GetClientRect(h)
            if r>l and b>t: result.append(f'0x{h:X} | {g.GetClassName(h)} | {r-l}x{b-t}')
        return True
    g.EnumChildWindows(root,each,None)
    return result


def handle(label): return int(label.split(' | ',1)[0],16)


def frame_bounds(hwnd):
    rect=wt.RECT()
    hr=ct.windll.dwmapi.DwmGetWindowAttribute(wt.HWND(hwnd),9,ct.byref(rect),ct.sizeof(rect))
    dwm=(rect.left,rect.top,rect.right,rect.bottom) if hr==0 else None
    return dwm,g.GetWindowRect(hwnd)


class FrameGeometryMismatch(RuntimeError):
    pass


def client_crop(hwnd,w,h):
    """WGC captures visible frame bounds; map to client area without guessing scale."""
    x,y=g.ClientToScreen(hwnd,(0,0)); _,_,cw,ch=g.GetClientRect(hwnd)
    for rect in frame_bounds(hwnd):
        if rect is None: continue
        l,t,r,b=rect
        dx,dy=x-l,y-t
        if (r-l,b-t)==(w,h) and 0<=dx<=w-cw and 0<=dy<=h-ch:
            return dx,dy,cw,ch
    raise FrameGeometryMismatch(f'WGC {w}x{h}: границы окна не совпадают с клиентской областью. Дождитесь стабилизации размера окна.')


class Window:
    def __init__(self, label, target):
        if not label: raise ValueError('Выберите окно LDPlayer')
        self.hwnd=handle(label); self.serial=label; self.owner=pid(self.hwnd)
        if not is_ld(self.hwnd): raise ValueError('Выбранное окно не принадлежит LDPlayer')
        self.target=None if not target or target.startswith('Auto') else handle(target)
        self.cv=threading.Condition(); self.latest=None; self.seq=0; self.used=0; self.closed=False; self.control=None; self.frame_ms=0; self.size=None; self.last_time=0; self.failure=None; self.geometry_error=None; self.geometry_valid=False; self.last_size=None; self.capture_count=0; self.read_count=0; self.skipped_count=0; self.prep_ms=0.0; self.metrics_at=time.perf_counter(); self.metrics_prev=(0,0,0,0)
    def __enter__(self):
        self.check()
        self.capture=WindowsCapture(cursor_capture=False,window_hwnd=self.hwnd)
        @self.capture.event
        def on_frame_arrived(frame, capture_control):
            try:
                ts=time.perf_counter(); arr=frame.frame_buffer
                dx,dy,w,h=client_crop(self.hwnd,frame.width,frame.height)
                # Keep the original BGRA layout; own the buffer beyond this callback.
                # BGR view retains the previous public HxWx3 shape without conversion.
                img=arr[dy:dy+h,dx:dx+w].copy()[:,:,:3]
                with self.cv:
                    self.frame_ms=(ts-self.last_time)*1000 if self.last_time else 0
                    self.capture_count+=1; self.prep_ms=(time.perf_counter()-ts)*1000; self.last_time=ts; self.latest=img; self.seq+=1; self.geometry_error=None; self.geometry_valid=True; self.last_size=(w,h); self.cv.notify_all()
            except FrameGeometryMismatch as exc:
                # WGC can briefly deliver a frame from the previous window size.
                # Discard it rather than guessing coordinates or stopping capture.
                with self.cv:
                    self.capture_count+=1; self.geometry_error=str(exc); self.geometry_valid=False; self.used=self.seq; self.cv.notify_all()
            except Exception as exc:
                with self.cv: self.failure=str(exc); self.cv.notify_all()
                capture_control.stop()
        @self.capture.event
        def on_closed():
            with self.cv: self.closed=True; self.cv.notify_all()
        self.control=self.capture.start_free_threaded(); return self
    def __exit__(self,*args):
        if self.control is not None and not self.control.is_finished(): self.control.stop()
    def check(self):
        if not g.IsWindow(self.hwnd) or pid(self.hwnd)!=self.owner or not g.IsWindowVisible(self.hwnd): raise RuntimeError('Окно LDPlayer закрыто или скрыто')
        if g.IsIconic(self.hwnd): raise RuntimeError('LDPlayer свёрнут. Оставьте окно открытым (можно перекрыть другим окном).')
    def frame(self,stop,after=None):
        deadline=time.monotonic()+3
        with self.cv:
            while self.seq==self.used or (after is not None and self.last_time<=after):
                if stop.is_set(): raise InterruptedError
                if self.failure: raise RuntimeError(self.failure)
                if self.closed: raise RuntimeError('WGC завершил захват')
                if time.monotonic()>=deadline: raise RuntimeError(self.geometry_error or 'Нет новых кадров WGC 3 секунды. Проверьте отрисовку LDPlayer.')
                self.cv.wait(.05)
            if self.failure or self.closed: raise RuntimeError(self.failure or 'WGC завершил захват')
            self.skipped_count+=max(0,self.seq-self.used-1); self.used=self.seq; self.read_count+=1; img=self.latest
        self.check(); self.size=(img.shape[1],img.shape[0]); return img
    def metrics(self):
        with self.cv:
            now=time.perf_counter()
            elapsed=max(now-self.metrics_at,1e-9)
            counts=(self.capture_count,self.seq,self.read_count,self.skipped_count)
            rates=tuple((a-b)/elapsed for a,b in zip(counts,self.metrics_prev))
            self.metrics_at=now; self.metrics_prev=counts
            age=(now-self.last_time)*1000 if self.last_time else None
            return (*rates,self.prep_ms,age)
    def guard(self,stop):
        if stop.is_set(): raise InterruptedError
        self.check()
        if self.failure or self.closed: raise RuntimeError(self.failure or 'Захват завершён')
        with self.cv:
            if not self.geometry_valid: raise RuntimeError(self.geometry_error or 'Нет корректного кадра WGC. Клики остановлены.')
            if self.size is None or self.last_size!=self.size or tuple(g.GetClientRect(self.hwnd)[2:])!=self.size:
                raise RuntimeError('Размер окна изменился. Остановка. Настройте координаты заново.')
        if time.perf_counter()-self.last_time>0.5: raise RuntimeError('Кадр устарел. Клики остановлены.')
    def tap(self,point,stop):
        self.guard(stop); x,y=map(int,point); w,h=self.size
        if not (0<=x<w and 0<=y<h): raise ValueError('Точка вне окна')
        screen=g.ClientToScreen(self.hwnd,(x,y)); target=self.target or self.hwnd
        if self.target is None:
            for _ in range(16):
                local=g.ScreenToClient(target,screen)
                child=g.ChildWindowFromPointEx(target,local,1|2|4)
                if not child or child==target: break
                target=child
        if not g.IsWindow(target) or (target!=self.hwnd and not g.IsChild(self.hwnd,target)): raise RuntimeError('Целевое дочернее окно больше не принадлежит LDPlayer')
        xx,yy=g.ScreenToClient(target,screen); _,_,ww,hh=g.GetClientRect(target)
        if not (0<=xx<min(ww,32768) and 0<=yy<min(hh,32768)): raise RuntimeError('Точка вне выбранного дочернего окна')
        lp=xx|(yy<<16)
        if stop.is_set(): raise InterruptedError
        g.PostMessage(target,con.WM_MOUSEMOVE,0,lp)
        g.PostMessage(target,con.WM_LBUTTONDOWN,con.MK_LBUTTON,lp)
        g.PostMessage(target,con.WM_LBUTTONUP,0,lp)
        return f'0x{target:X} ({xx}, {yy})'
