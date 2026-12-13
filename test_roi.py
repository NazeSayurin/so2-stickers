"""Offline protocol, color and scan compatibility. No game access."""
import io,json,unittest
from pathlib import Path
import numpy as np
import test_cycle as tc
from roi_protocol import HEADER, region_list, read_frame

class RoiTests(unittest.TestCase):
    def setUp(self):
        root=Path(__file__).parent
        self.c=json.loads((root/'config.defaults.json').read_text());self.c.update(json.loads((root/'config.json').read_text()))
        self.regions=region_list(self.c)
        self.img=np.random.default_rng(12).integers(0,256,(966,1029,4),dtype=np.uint8)
    def stream(self):
        data=b''.join(self.img[y:y+h,x:x+w].tobytes() for x,y,w,h in self.regions)
        return HEADER.pack(b'SPC4',1029,966,1234,200,len(data))+data
    def test_scan_matches_full_frame(self):
        img,ts,ms=read_frame(io.BytesIO(self.stream()),self.regions,(1029,966))
        self.assertEqual(tc.b.scan(img,self.c),tc.b.scan(self.img[:,:,:3],self.c))
        self.assertEqual(tc.b.scan(img,self.c,True),tc.b.scan(self.img[:,:,:3],self.c,True))
        self.assertEqual(ts,1234);self.assertEqual(ms,0.2)
    def test_pixels_and_independent_points(self):
        self.c.update(cancel_check=[500,300],buy_check=[900,240]);self.regions=region_list(self.c)
        img,*_=read_frame(io.BytesIO(self.stream()),self.regions,(1029,966))
        self.assertEqual(tc.b.rgb(img,500,300),tc.b.rgb(self.img[:,:,:3],500,300))
        self.assertEqual(tc.b.rgb(img,900,840),tc.b.rgb(self.img[:,:,:3],900,840))
        with self.assertRaises(IndexError):img[0,0]
    def test_corrupt_and_truncated(self):
        for data in [b'BAD!'+self.stream()[4:],self.stream()[:-1]]:
            with self.assertRaises((ValueError,EOFError)):read_frame(io.BytesIO(data),self.regions,(1029,966))
    def test_config_regions(self):
        tc.b.validate(self.c,self.img.shape)
        self.assertEqual(len(self.regions),30)
        self.assertEqual(sum(w*h*4 for x,y,w,h in self.regions),25184)

if __name__=='__main__':unittest.main()
