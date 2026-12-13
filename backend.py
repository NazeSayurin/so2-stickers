import time
import cv2
import numpy as np
from wintransport import Window, windows

# Small ROIs do not benefit from a large OpenCV worker pool.
cv2.setNumThreads(1)

# Turbo deliberately skips confirmation-color detection; fixed preset is isolated
# from saved calibration and the normal mode.
TURBO = dict(fast_mode=2, confirm_wait_ms=5, confirm_clicks=3,
             after_confirm_ms=10, refresh_gap_ms=5, refresh_settle_ms=0)


POINTS = ('top','bottom','buy','confirm','update','cancel','okey')
COLOR_KEYS = {'buy':'buy_color_max','confirm':'confirm_color','update':'update_color','cancel':'cancel_color','okey':'ok_color'}
CHECK_POINTS = tuple(k+'_check' for k in COLOR_KEYS)

def check_point(c,key):
    point=c.get(key+'_check')
    return c[key] if point is None else point

def rgb(frame,x,y):
    b,g,r=map(int,frame[y,x]); return (r<<16)|(g<<8)|b

def validate(c,shape):
    h,w=shape[:2]
    for k in POINTS+CHECK_POINTS:
        p=c.get(k)
        if k in CHECK_POINTS and p is None: continue
        if not isinstance(p,(list,tuple)) or len(p)!=2 or not all(isinstance(x,int) for x in p) or not(0<=p[0]<w and 0<=p[1]<h): raise ValueError(f'{k}: точка вне кадра {w}×{h}')
    if not(c['top'][0]<c['bottom'][0] and c['top'][1]<c['bottom'][1]): raise ValueError('top должен быть выше и левее bottom')
    if not 1<=c['slot_count']<=50 or c['slot_height']<1: raise ValueError('Неверное число/высота строк')
    if any(c[k][1]+(c['slot_count']-1)*c['slot_height']>=h for k in ('top','bottom','buy')): raise ValueError('Последний лот вне кадра. Уменьшите slot_count.')
    if check_point(c,'buy')[1]+(c['slot_count']-1)*c['slot_height']>=h: raise ValueError('Последняя точка проверки цвета покупки вне кадра')
    if not 0<=c['canny_low']<=c['canny_high']<=255 or c['contours']<0 or c['min_contour_area']<0: raise ValueError('Проверьте параметры контуров')
    if type(c['max_attempts']) is not int or c['max_attempts']<0 or not 1<=c['confirm_clicks']<=3: raise ValueError('Проверьте max_attempts / confirm_clicks')
    for k in ('refresh_ms','confirm_wait_ms','after_confirm_ms','refresh_gap_ms','refresh_settle_ms'):
        if c[k]<0: raise ValueError(k)
    if c['refresh_ms'] < 1000: raise ValueError('Интервал обновления: не менее 1000 мс')
    if c.get('fast_mode',1) not in (0,1,2): raise ValueError('fast_mode: 0, 1 или 2')
    for k in COLOR_KEYS.values():
        if c[k] is None and k!='buy_color_max': continue
        if not isinstance(c[k],int) or not 0<=c[k]<=0xffffff: raise ValueError(k)

def scan(frame,c,first_hit=False):
    x1,y1=c['top']; x2,y2=c['bottom']; bx,by=check_point(c,'buy'); result=[]
    for i in range(c['slot_count']):
        d=i*c['slot_height']; color=rgb(frame,bx,by+d)
        if first_hit and color>=c['buy_color_max']:
            result.append((i,0,color,False)); continue
        roi=frame[y1+d:y2+d,x1:x2]
        gray=cv2.cvtColor(roi,cv2.COLOR_BGR2GRAY)
        edges=cv2.Canny(gray,c['canny_low'],c['canny_high'])
        found,_=cv2.findContours(edges,cv2.RETR_EXTERNAL,cv2.CHAIN_APPROX_SIMPLE)
        n=sum(cv2.contourArea(t)>=c['min_contour_area'] for t in found)
        result.append((i,n,color,n>c['contours'] and color<c['buy_color_max']))
        if first_hit and result[-1][3]: break
    return result

def loop(win,c,mode,stop,publish,log,expected_shape=None):
    def wait(ms):
        if stop.is_set() or (ms>0 and stop.wait(ms/1000)): raise InterruptedError
    def frame(after=None):
        f=win.frame(stop,after=after); return f,win.frame_ms
    def match(f,key):
        val=c[COLOR_KEYS[key]]; return val is not None and rgb(f,*check_point(c,key))==val
    def tap(key): win.tap(c[key],stop)
    # One click per continuous appearance of each dialog, including the post-buy path.
    modal_latched={'okey':False,'cancel':False}
    def handle_modal(f):
        visible={key:match(f,key) for key in modal_latched}
        for key in modal_latched:
            if not visible[key]: modal_latched[key]=False
        for key in ('okey','cancel'):
            if visible[key]:
                if not modal_latched[key]:
                    tap(key)
                    modal_latched[key]=True
                    log(f'{key}: один клик; повтор только после исчезновения цвета')
                return True
        return False
    def refresh():
        tap('update'); wait(c['refresh_gap_ms']); tap('update'); wait(c['refresh_settle_ms'])
    turbo=mode=='live' and c.get('fast_mode',1)==2
    if mode=='live' and not turbo:
        if c['confirm_color'] is None: raise ValueError('Для покупок настройте точный цвет подтверждения')
        # First frame establishes the client size; guard must not run before it.
    next_refresh=None; attempts=0; expected=None
    fast=bool(c.get('fast_mode',1)) and mode=='live'
    last_publish=0.0
    def show(f,rows,ms):
        nonlocal last_publish
        now=time.perf_counter()
        if (not fast and not getattr(win,'native',False)) or now-last_publish>=(1.0 if turbo else 0.25):
            publish(f,rows,ms); last_publish=now
    while not stop.is_set():
        f,ms=frame(); received=time.perf_counter()
        if stop.is_set(): break
        if mode=='diagnostics':
            if time.perf_counter()-last_publish>=0.25:
                publish(f,[],ms); last_publish=time.perf_counter()
            continue
        if mode=='camera':
            publish(f,[],ms); wait(70); continue
        if expected is None:
            validate(c,f.shape)
            if expected_shape is not None and f.shape!=expected_shape:
                raise RuntimeError('Размер кадра отличается от превью. Проверьте координаты повторно.')
            expected=f.shape
            if mode=='live':
                win.guard(stop)
                next_refresh=time.perf_counter()+c['refresh_ms']/1000
                limit = str(c['max_attempts']) if c['max_attempts'] else 'до СТОП'
                log(f'Автопокупка запущена: {f.shape[1]}×{f.shape[0]}, лимит: {limit}')
        if f.shape!=expected: raise RuntimeError('Размер окна изменилось; остановка')
        if mode=='preview':
            rows=scan(f,c); show(f,rows,ms);
            if not getattr(win,'native',False): wait(10)
            continue
        if handle_modal(f):
            show(f,[],ms); continue
        # Only this timer may send update clicks, including after a purchase.
        # Do not scan the stale pre-refresh frame after the double click.
        if time.perf_counter() >= next_refresh:
            refresh()
            next_refresh=time.perf_counter()+c['refresh_ms']/1000
            continue
        rows=scan(f,c,first_hit=fast)
        hit=next((i for i,n,col,yes in rows if yes),None)
        if hit is not None:
            if not turbo and match(f,'confirm'): raise RuntimeError('Цвет подтверждения уже присутствует до покупки. Проверьте настройку confirm_color.')
            target=win.tap((c['buy'][0],c['buy'][1]+hit*c['slot_height']),stop)
            sent=time.perf_counter()
            if turbo:
                # No frame/color round trip, no artificial gaps between confirm clicks.
                wait(c['confirm_wait_ms'])
                seen=time.perf_counter()
                for j in range(c['confirm_clicks']):
                    tap('confirm')
                confirmed=time.perf_counter()
                attempts+=1
                log(f'TURBO: попытка {attempts}, лот {hit+1}; кадр→клик {(sent-received)*1000:.2f} мс; клик→последнее подтверждение {(confirmed-sent)*1000:.2f} мс. Успех не проверен')
            else:
                log(f'Лот {hit+1}: сообщения покупки отправлены в {target}; кадр→отправка {(sent-received)*1000:.2f} мс')
                if not fast: wait(c['confirm_wait_ms'])
                deadline=time.monotonic()+1.5
                while True:
                    post,ms=frame(after=sent if fast else None); show(post,[],ms)
                    if post.shape!=expected: raise RuntimeError('Изменилось разрешение')
                    if match(post,'confirm'): break
                    if time.monotonic()>=deadline: raise RuntimeError('Цвет подтверждения не совпал: проверьте реакцию LDPlayer на фоновый клик и confirm_color. Покупка не подтверждена')
                    if not fast: wait(20)
                seen=time.perf_counter()
                for j in range(c['confirm_clicks']):
                    tap('confirm')
                    if j+1<c['confirm_clicks']: wait(10)
                confirmed=time.perf_counter()
                attempts+=1; log(f'Попытка {attempts}, лот {hit+1}; покупка→цвет {(seen-sent)*1000:.2f} мс; цвет→отправка подтверждения {(confirmed-seen)*1000:.2f} мс. Успех не проверен')
            wait(c['after_confirm_ms'])
            if c['max_attempts'] and attempts>=c['max_attempts']:
                log(f'Достигнут лимит: {attempts} попыток. Цикл завершён.')
                return
            post,ms=frame(after=confirmed if turbo else None); show(post,[],ms)
            if post.shape!=expected: raise RuntimeError('Изменилось разрешение')
            handle_modal(post)
            continue
        show(f,rows,ms)
        if not fast: wait(1)
