"""Native ROI capture replaces WGC Python callback in analysis modes.
The original Win32 input validation is inherited unchanged."""
import ctypes as ct
import json, os, subprocess, sys, tempfile, threading, time
from pathlib import Path
import win32gui as g
from wintransport import Window, frame_bounds
from roi_protocol import region_list, read_frame

ROOT=Path(__file__).resolve().parent
EXE=ROOT/'native'/'target'/'release'/'sticker-native-capture.exe'

class NativeWindow(Window):
    def __init__(self,label,target,c):
        super().__init__(label,target)
        self.regions=region_list(c); self.c=c; self.process=None; self.reader=None; self.tmp=None; self.errfile=None
        self.source_origin=0.; self.last_source=0.; self.last_size=None; self.native=True
    def __enter__(self):
        self.check()
        if not EXE.exists():raise RuntimeError('Нативное ядро не собрано. Запустите build_native.bat')
        x,y=g.ClientToScreen(self.hwnd,(0,0)); _,_,w,h=g.GetClientRect(self.hwnd)
        from backend import validate
        validate(self.c,(h,w,3))
        geoms=[]
        for rect in frame_bounds(self.hwnd):
            if rect is None:continue
            l,t,r,b=rect; dx,dy=x-l,y-t
            if 0<=dx<=r-l-w and 0<=dy<=b-t-h:
                entry=dict(frame_w=r-l,frame_h=b-t,dx=dx,dy=dy,w=w,h=h)
                if entry not in geoms:geoms.append(entry)
        if not geoms:raise RuntimeError('Не удалось определить клиентскую область')
        self.initial_geometry=geoms; self.expected=(w,h)
        qpc=ct.c_longlong(); freq=ct.c_longlong()
        if not ct.windll.kernel32.QueryPerformanceFrequency(ct.byref(freq)) or not ct.windll.kernel32.QueryPerformanceCounter(ct.byref(qpc)):raise RuntimeError('QPC недоступен')
        self.source_origin=time.perf_counter()-qpc.value/freq.value
        try:
            self.tmp=tempfile.TemporaryDirectory(prefix='sticker-native-'); p=Path(self.tmp.name)/'request.json'
            p.write_text(json.dumps(dict(hwnd=self.hwnd,geometry=geoms,regions=[dict(zip(('x','y','w','h'),r)) for r in self.regions])),encoding='utf-8')
            self.errfile=open(Path(self.tmp.name)/'stderr.txt','w+b')
            args=[str(EXE),str(p)]
            # Custom WGC intervals require a recent Windows build. For older systems
            # use OS defaults; environment override is useful for A/B comparisons.
            if sys.getwindowsversion().build<26100 or os.environ.get('SPC_DEFAULT_INTERVAL')=='1':args.append('--default-interval')
            self.process=subprocess.Popen(args,stdout=subprocess.PIPE,stderr=self.errfile,stdin=subprocess.DEVNULL,creationflags=subprocess.CREATE_NO_WINDOW,bufsize=0)
            self.reader=threading.Thread(target=self._read,name='native-roi-reader',daemon=True); self.reader.start()
            return self
        except BaseException:
            self.__exit__(None,None,None); raise
    def _read(self):
        try:
            while True:
                img,ts,prep=read_frame(self.process.stdout,self.regions,self.expected)
                t=ts/10_000_000+self.source_origin
                now=time.perf_counter()
                if t>now+0.1:raise RuntimeError('Время кадра QPC не совпадает с часами Windows')
                with self.cv:
                    self.capture_count+=1
                    if t<=self.last_source:continue
                    self.frame_ms=(t-self.last_source)*1000 if self.last_source else 0
                    self.last_source=t; self.prep_ms=prep; self.last_time=t
                    self.latest=img; self.seq+=1; self.last_size=self.expected; self.geometry_valid=True; self.cv.notify_all()
        except Exception as exc:
            with self.cv:
                self.failure=str(exc); self.cv.notify_all()
    def frame(self,stop,after=None):
        try:
            img=super().frame(stop,after)
            # Do not consume a frame after a client geometry change, even if a stale
            # packet was still in the pipe. Movement is OK if relative offsets match.
            x,y=g.ClientToScreen(self.hwnd,(0,0)); _,_,w,h=g.GetClientRect(self.hwnd)
            if (w,h)!=self.expected:raise RuntimeError('Размер LDPlayer изменился. Перенастройте координаты.')
            current=[]
            for rect in frame_bounds(self.hwnd):
                if rect is None:continue
                l,t,r,b=rect; dx,dy=x-l,y-t
                if 0<=dx<=r-l-w and 0<=dy<=b-t-h:current.append(dict(frame_w=r-l,frame_h=b-t,dx=dx,dy=dy,w=w,h=h))
            if not all(a in current for a in self.initial_geometry):raise RuntimeError('Изменились границы клиентской области')
            return img
        except RuntimeError as exc:
            details=''
            if self.process and self.process.poll() is not None and self.errfile:
                self.errfile.seek(0); details=self.errfile.read().decode('utf-8','replace').strip()
            raise RuntimeError(str(exc)+(f' | Rust: {details}' if details else '')) from exc
    def __exit__(self,*args):
        if self.process:
            if self.process.poll() is None:self.process.terminate()
            try:self.process.wait(timeout=2)
            except subprocess.TimeoutExpired:self.process.kill(); self.process.wait()
            if self.reader:self.reader.join(timeout=2)
            if self.process.stdout:self.process.stdout.close()
        if self.errfile:self.errfile.close()
        if self.tmp:self.tmp.cleanup()
