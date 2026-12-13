"""Pure ROI protocol and frame adapter. No Windows imports; offline-testable."""
import struct
import numpy as np

HEADER=struct.Struct('<4sIIqII')

def region_list(c):
    x,y=c['top']; x2,y2=c['bottom']
    n=c['slot_count']; step=c['slot_height']
    if not 1<=n<=50 or step<=0 or x2<=x or y2<=y: raise ValueError('Неверные координаты областей')
    regions=[]
    def add(x,y,w=1,h=1):
        r=(x,y,w,h)
        if r not in regions:regions.append(r)
    bx,by=c.get('buy_check') or c['buy']
    for i in range(n):
        add(x,y+i*step,x2-x,y2-y)
        add(bx,by+i*step)
    for key in ('cancel','okey','confirm','update'):
        add(*(c.get(key+'_check') or c[key]))
    return regions

def read_exact(stream,n):
    out=bytearray(n); view=memoryview(out); pos=0
    while pos<n:
        got=stream.readinto(view[pos:])
        if not got:raise EOFError('Поток Rust завершился')
        pos+=got
    return out

class RoiFrame:
    """Only calibrated rectangles are accessible; never fabricate other pixels."""
    def __init__(self,w,h,regions,payload):
        self.shape=(h,w,3); self.regions={}; p=0
        for x,y,rw,rh in regions:
            n=rw*rh*4
            self.regions[(x,y,rw,rh)]=np.frombuffer(payload,dtype=np.uint8,count=n,offset=p).reshape(rh,rw,4)[:,:,:3]
            p+=n
        if p!=len(payload):raise ValueError('Размер ROI payload не совпадает')
    def __getitem__(self,key):
        y,x=key
        if isinstance(x,slice) and isinstance(y,slice):
            return self.regions[(x.start,y.start,x.stop-x.start,y.stop-y.start)]
        if isinstance(x,int) and isinstance(y,int):
            for (rx,ry,rw,rh),arr in self.regions.items():
                if rx<=x<rx+rw and ry<=y<ry+rh:return arr[y-ry,x-rx]
        raise IndexError('Пиксель не захватывается в режиме ROI')

def read_frame(stream,regions,expected_size):
    magic,w,h,ts,prep,n=HEADER.unpack(read_exact(stream,HEADER.size))
    if magic!=b'SPC4' or (w,h)!=expected_size or n!=sum(r[2]*r[3]*4 for r in regions) or ts<=0:raise ValueError('Некорректный заголовок нативного кадра')
    return RoiFrame(w,h,regions,read_exact(stream,n)),ts,prep/1000
