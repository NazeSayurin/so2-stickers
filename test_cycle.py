"""Offline loop tests. No Windows API calls, real clicks or game connection."""
import json
import sys
import threading
import types
import unittest
from unittest.mock import patch
from pathlib import Path
import numpy as np
import cv2

sys.modules['wintransport'] = types.SimpleNamespace(Window=object, windows=lambda: [])
import backend as b

class FakeWindow:
    frame_ms=5.5
    def __init__(self, image):
        self.image=image; self.clicks=[]; self.frames=0
    def frame(self, stop, after=None):
        if stop.is_set(): raise InterruptedError
        self.frames+=1
        return self.image
    def guard(self, stop):
        if stop.is_set(): raise InterruptedError
    def tap(self, point, stop):
        self.guard(stop); self.clicks.append(tuple(point)); return 'fake'

class CycleTest(unittest.TestCase):
    def setUp(self):
        self.c=json.loads(Path(__file__).with_name('config.defaults.json').read_text())
        self.c.update(b.TURBO)
        self.c.update(top=[2,2],bottom=[32,28],buy=[40,10],confirm=[50,50],update=[60,60],cancel=[70,70],okey=[80,80],slot_count=1,slot_height=30,confirm_wait_ms=0,after_confirm_ms=0,refresh_gap_ms=0,refresh_settle_ms=0,ok_color=None,cancel_color=None,update_color=None)
        self.image=np.zeros((100,100,3),np.uint8)
        cv2.rectangle(self.image,(5,5),(10,13),(255,255,255),-1)
        cv2.rectangle(self.image,(19,5),(25,15),(255,255,255),-1)
        self.stop=threading.Event(); self.win=FakeWindow(self.image); self.logs=[]
        self.assertTrue(b.scan(self.image,self.c)[0][3])
    def run_cycle(self,limit, stop_after=None):
        self.c['max_attempts']=limit
        def log(msg):
            self.logs.append(msg)
            if stop_after and sum('TURBO: попытка' in t for t in self.logs)>=stop_after:self.stop.set()
        with patch.object(b.time,'perf_counter',return_value=0.0):
            try:b.loop(self.win,self.c,'live',self.stop,lambda *args:None,log)
            except InterruptedError:
                self.assertTrue(self.stop.is_set())
    def test_unlimited(self):
        self.run_cycle(0,stop_after=100)
        self.assertEqual(self.win.clicks.count((40,10)),100)
        self.assertEqual(self.win.clicks.count((50,50)),300)
        # The fast simulated purchases must not each trigger a refresh.
        self.assertEqual(self.win.clicks.count((60,60)),0)
    def test_limit_one(self):
        self.run_cycle(1)
        self.assertEqual(self.win.clicks.count((40,10)),1)
    def test_limit_three(self):
        self.run_cycle(3)
        self.assertEqual(self.win.clicks.count((40,10)),3)
    def test_negative_limit_rejected(self):
        self.c['max_attempts']=-1
        with self.assertRaises(ValueError): b.validate(self.c,self.image.shape)
    def test_stop_before_click(self):
        self.stop.set(); self.run_cycle(0)
        self.assertEqual(self.win.clicks,[])
    def test_wrong_shape(self):
        with self.assertRaises(RuntimeError): b.loop(self.win,self.c,'live',self.stop,lambda *args:None,self.logs.append,expected_shape=(101,100,3))
        self.assertEqual(self.win.clicks,[])

    def timed_run(self, with_hits=False, modal=None):
        self.c.update(refresh_ms=2000, max_attempts=0, update_color=0)
        if not with_hits: self.win.image=np.zeros_like(self.image)
        clock=[0.0]; stamps=[]
        orig_frame=self.win.frame; orig_tap=self.win.tap
        def frame(stop,after=None):
            clock[0]+=0.125
            if clock[0]>6.5: stop.set(); raise InterruptedError
            if modal: self.win.image[80,80]=0 if clock[0]<0.5 else 255
            return orig_frame(stop,after)
        def tap(point,stop):
            orig_tap(point,stop)
            if tuple(point)==(60,60): stamps.append(clock[0])
        self.win.frame=frame; self.win.tap=tap
        if modal:self.c['ok_color']=0
        with patch.object(b.time,'perf_counter',side_effect=lambda:clock[0]):
            try: b.loop(self.win,self.c,'live',self.stop,lambda *a:None,self.logs.append)
            except InterruptedError: pass
        self.assertEqual(len(stamps),6)
        self.assertGreaterEqual(stamps[0],2.0)
        for i in range(0,len(stamps),2):
            self.assertEqual(stamps[i],stamps[i+1])
            if i: self.assertGreaterEqual(stamps[i]-stamps[i-2],2.0)
    def test_matching_update_color_does_not_spam(self):
        self.timed_run()
    def test_purchases_do_not_bypass_refresh_timer(self):
        self.timed_run(with_hits=True)
        self.assertGreater(self.win.clicks.count((40,10)),3)
    def test_ok_does_not_bypass_refresh_timer(self):
        self.timed_run(modal=True)
        self.assertGreater(self.win.clicks.count((80,80)),0)
    def test_zero_refresh_rejected(self):
        self.c['refresh_ms']=0
        with self.assertRaises(ValueError): b.validate(self.c,self.image.shape)

    def run_frames(self, images):
        frames=iter(images)
        def frame(stop,after=None):
            try: return next(frames)
            except StopIteration: stop.set(); raise InterruptedError
        self.win.frame=frame
        self.c['max_attempts']=0
        with patch.object(b.time,'perf_counter',return_value=0.0):
            try: b.loop(self.win,self.c,'live',self.stop,lambda *a:None,self.logs.append)
            except InterruptedError: pass

    def test_cancel_one_click_per_appearance(self):
        self.c.update(cancel_check=[12,90],cancel_color=0x112233)
        on=np.zeros_like(self.image); on[90,12]=[0x33,0x22,0x11]
        off=np.zeros_like(on)
        self.run_frames([on]*20+[off]*2+[on]*20)
        self.assertEqual(self.win.clicks,[(70,70),(70,70)])

    def test_ok_one_click_per_appearance(self):
        self.c.update(okey_check=[12,90],ok_color=0x112233)
        on=np.zeros_like(self.image); on[90,12]=[0x33,0x22,0x11]
        off=np.zeros_like(on)
        self.run_frames([on]*20+[off]+[on]*20)
        self.assertEqual(self.win.clicks,[(80,80),(80,80)])

    def test_post_buy_cancel_not_clicked_twice(self):
        self.c.update(cancel_check=[12,90],cancel_color=0x112233)
        on=np.zeros_like(self.image); on[90,12]=[0x33,0x22,0x11]
        self.run_frames([self.image]+[on]*30)
        self.assertEqual(self.win.clicks,[(40,10)]+[(50,50)]*3+[(70,70)])

    def test_buy_separate_color_point(self):
        self.c['buy_check']=[42,10]
        self.image[10,40]=255
        self.assertTrue(b.scan(self.image,self.c)[0][3])
        self.image[10,42]=255
        self.assertFalse(b.scan(self.image,self.c)[0][3])

    def test_bgra_view_matches_bgr(self):
        bgra=cv2.cvtColor(self.image,cv2.COLOR_BGR2BGRA)
        view=bgra[:,:,:3]
        self.assertFalse(view.flags.c_contiguous)
        self.assertEqual(b.scan(view,self.c),b.scan(self.image,self.c))
        self.assertEqual(b.rgb(view,5,5),b.rgb(self.image,5,5))
    def test_diagnostics_never_clicks(self):
        images=iter([self.image]*20)
        def frame(stop,after=None):
            try:return next(images)
            except StopIteration:stop.set(); raise InterruptedError
        self.win.frame=frame
        try:b.loop(self.win,self.c,'diagnostics',self.stop,lambda *a:None,self.logs.append)
        except InterruptedError:pass
        self.assertEqual(self.win.clicks,[])

    def test_old_config_fallback(self):
        self.assertEqual(b.check_point(self.c,'cancel'),self.c['cancel'])
        self.c['cancel_check']=None
        self.assertEqual(b.check_point(self.c,'cancel'),self.c['cancel'])

    def test_check_point_bounds(self):
        self.c['cancel_check']=[100,0]
        with self.assertRaises(ValueError): b.validate(self.c,self.image.shape)
        self.c['cancel_check']=None
        self.c['slot_count']=2; self.c['buy_check']=[10,85]
        with self.assertRaises(ValueError): b.validate(self.c,self.image.shape)

if __name__=='__main__':unittest.main()
