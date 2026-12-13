use crate::{engine::{self,Config,Region,Row,Scanner,Latch},win::{self,Target}};
use std::{error::Error,ffi::c_void,sync::{Arc,Mutex,Condvar,atomic::{AtomicBool,Ordering}},thread,time::{Duration,Instant}};
use windows::Win32::Graphics::{Direct3D11::*,Dxgi::Common::DXGI_SAMPLE_DESC};
use windows_capture::{capture::{Context,GraphicsCaptureApiHandler},frame::Frame,graphics_capture_api::InternalCaptureControl,settings::{ColorFormat,CursorCaptureSettings,DirtyRegionSettings,DrawBorderSettings,MinimumUpdateIntervalSettings,SecondaryWindowSettings,Settings},window::Window};
type Failure=Box<dyn Error+Send+Sync>;type Res<T>=Result<T,Failure>;
#[derive(Clone,Copy,PartialEq,Eq,Debug)] pub enum Mode{Camera,Preview,Inspect,Live,Turbo}
impl Mode {fn clicks(self)->bool{matches!(self,Self::Live|Self::Turbo)}}
#[derive(Default,Clone)]pub struct Stats{pub captured:u64,pub analyzed:u64,pub dropped:u64,pub attempts:u32,pub clicks:u64,pub rejected:u64,pub received:u64,pub current_colors:[u32;4],pub modal:[bool;2],pub phase:String,pub last_click:String,pub prep_ms:f64,pub age_ms:f64,pub scan_ms:f64,pub last_action_ms:f64,pub last_source:i64,pub rows:Vec<Row>,pub status:String}
#[derive(Clone)]pub struct Picture{pub w:u32,pub h:u32,pub data:Arc<Vec<u8>>,pub seq:u64}
struct Packet{ts:i64,data:Vec<u8>}
#[derive(Default)]pub struct Shared{pub stats:Mutex<Stats>,pub picture:Mutex<Option<Picture>>,pub debug:Mutex<Option<Arc<engine::DebugSnapshot>>>,mail:Mutex<Option<Packet>>,wake:Condvar,pub stop:AtomicBool,pub done:AtomicBool}
impl Shared{pub fn request_stop(&self){self.stop.store(true,Ordering::Release);self.wake.notify_all();}fn status(&self,s:impl Into<String>){self.stats.lock().unwrap().status=s.into()}}
#[derive(Clone)]struct Flags{target:Target,regions:Vec<Region>,mode:Mode,shared:Arc<Shared>}
struct Capture{flags:Flags,staging:ID3D11Texture2D,last_ts:i64,last_preview:Instant}
impl GraphicsCaptureApiHandler for Capture{
 type Flags=Flags;type Error=Failure;
 fn new(ctx:Context<Flags>)->Res<Self>{let flags=ctx.flags;let aw=flags.regions.iter().map(|r|r.w).max().ok_or("No regions")?;let ah=flags.regions.iter().try_fold(0u32,|a,r|a.checked_add(r.h)).ok_or("Atlas overflow")?;if aw==0||ah==0||aw>16384||ah>16384||aw as u64*ah as u64>16_777_216{return Err("Invalid atlas dimensions".into())}let d=D3D11_TEXTURE2D_DESC{Width:aw,Height:ah,MipLevels:1,ArraySize:1,Format:windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Usage:D3D11_USAGE_STAGING,BindFlags:0,CPUAccessFlags:D3D11_CPU_ACCESS_READ.0 as u32,MiscFlags:0};let mut t=None;unsafe{ctx.device.CreateTexture2D(&d,None,Some(&mut t))?}Ok(Self{flags,staging:t.ok_or("No texture")?,last_ts:-1,last_preview:Instant::now()-Duration::from_secs(1)})}
 fn on_frame_arrived(&mut self,frame:&mut Frame<'_>,control:InternalCaptureControl)->Res<()>{let s=&self.flags.shared;if s.stop.load(Ordering::Acquire){control.stop();return Ok(())}let start=Instant::now();let source_ts=frame.timestamp()?.Duration;if source_ts<=self.last_ts{return Ok(())}self.last_ts=source_ts;let ts=normalize_source_ts(source_ts,win::qpc_100ns());let Some(g)=self.flags.target.geometry.iter().find(|g|g.fw==frame.width()&&g.fh==frame.height()).copied() else{return Ok(())};
 {let mut st=s.stats.lock().unwrap();st.captured+=1;st.last_source=ts;}
 if self.flags.mode==Mode::Camera&&self.last_preview.elapsed()<Duration::from_millis(65){return Ok(())}self.last_preview=Instant::now();
 let context=frame.device_context();let mut atlas_y=0;for r in &self.flags.regions{let b=D3D11_BOX{left:g.dx+r.x,top:g.dy+r.y,front:0,right:g.dx+r.x+r.w,bottom:g.dy+r.y+r.h,back:1};unsafe{context.CopySubresourceRegion(&self.staging,0,0,atlas_y,0,frame.as_raw_texture(),0,Some(&b));}atlas_y+=r.h;}
 let bytes=self.flags.regions.iter().map(|r|r.bytes()).sum();let mut payload=vec![0u8;bytes];let mut map=D3D11_MAPPED_SUBRESOURCE::default();unsafe{context.Map(&self.staging,0,D3D11_MAP_READ,0,Some(&mut map))?};let mut offset=0;let mut row=0;for r in &self.flags.regions{let n=r.w as usize*4;for _ in 0..r.h{let src=unsafe{std::slice::from_raw_parts((map.pData as *const u8).add(row*map.RowPitch as usize),n)};payload[offset..offset+n].copy_from_slice(src);offset+=n;row+=1;}}unsafe{context.Unmap(&self.staging,0)};
 let prep=start.elapsed().as_secs_f64()*1000.;if self.flags.mode==Mode::Camera{let mut st=s.stats.lock().unwrap();st.prep_ms=prep;st.analyzed+=1;st.age_ms=win::age_ms(ts);let seq=st.analyzed;drop(st);*s.picture.lock().unwrap()=Some(Picture{w:g.w,h:g.h,data:Arc::new(payload),seq});}else{let mut mail=s.mail.lock().unwrap();let dropped=mail.is_some();*mail=Some(Packet{ts,data:payload});drop(mail);let mut st=s.stats.lock().unwrap();st.prep_ms=prep;if dropped{st.dropped+=1}drop(st);s.wake.notify_one();}Ok(())}
 fn on_closed(&mut self)->Res<()>{self.flags.shared.status("Capture closed");self.flags.shared.request_stop();Ok(())}
}
// WGC can report a source timestamp slightly ahead of the callback's QPC.
// Use the actual callback clock as an upper bound for small future offsets.
// Preserve the original source timestamp for ordering/deduplication; never
// turn an old frame or a large clock discrepancy into a fresh frame.
const MAX_FUTURE_SKEW_100NS:i64=500_000; // 50 ms
fn normalize_source_ts(source:i64,callback_now:i64)->i64 {
    if callback_now>0 && source>callback_now && source.saturating_sub(callback_now)<=MAX_FUTURE_SKEW_100NS {
        callback_now
    } else { source }
}
#[cfg(test)]
mod clock_tests {
    use super::*;
    #[test] fn observed_future_offset_is_normalized() {
        assert_eq!(normalize_source_ts(10_049_300,10_000_000),10_000_000);
    }
    #[test] fn past_and_current_frames_keep_timestamp() {
        assert_eq!(normalize_source_ts(9_000_000,10_000_000),9_000_000);
        assert_eq!(normalize_source_ts(10_000_000,10_000_000),10_000_000);
    }
    #[test] fn large_clock_error_is_not_hidden() {
        assert_eq!(normalize_source_ts(10_500_001,10_000_000),10_500_001);
        assert_eq!(normalize_source_ts(10_000_000,0),10_000_000);
    }
    #[test] fn boundary_is_inclusive() {
        assert_eq!(normalize_source_ts(10_500_000,10_000_000),10_000_000);
    }
}
fn next(s:&Shared,after:i64)->Option<Packet>{let mut mail=s.mail.lock().unwrap();loop{if s.stop.load(Ordering::Acquire){return None}if let Some(p)=mail.take(){if p.ts>after{return Some(p)}}let (m,t)=s.wake.wait_timeout(mail,Duration::from_millis(100)).unwrap();mail=m;if t.timed_out(){return None}}}
fn wait(s:&Shared,ms:u64)->bool{let until=Instant::now()+Duration::from_millis(ms);while !s.stop.load(Ordering::Acquire){let rem=until.saturating_duration_since(Instant::now());if rem.is_zero(){return true}if rem>Duration::from_millis(2){thread::sleep(rem.min(Duration::from_millis(2)));}else{thread::yield_now();}}false}
fn tap(target:&Target,p:engine::Pt,s:&Shared,ts:i64)->Result<(),String>{let age=win::age_ms(ts);if !(0.0..=500.0).contains(&age){return Err(format!("Stale frame: {age:.1} ms; stopped"))}let detail=target.tap(p,&s.stop)?;let mut st=s.stats.lock().unwrap();st.clicks+=1;st.last_click=detail;Ok(())}
fn matched(v:&[u8],c:Option<u32>)->bool{c.is_some_and(|x|engine::color(v)==x)}
// One refresh scheduler owns all update clicks. Time is monotonic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefreshAction { Idle, WaitChecked, Recover, Pair { after_ok: bool } }
struct RefreshClock {
    interval: Duration,
    due: Instant,
    checked_since: Option<Instant>,
    recovered: bool,
    pending_ok: bool,
}
impl RefreshClock {
    fn new(now: Instant, interval_ms: u64) -> Self {
        let interval = Duration::from_millis(interval_ms.max(engine::MIN_REFRESH_MS));
        Self { interval, due: now + interval, checked_since: None, recovered: false, pending_ok: false }
    }
    fn modal(&mut self) {
        // A covered check box cannot establish uninterrupted visibility.
        self.checked_since = None;
        self.recovered = false;
    }
    fn ok_clicked(&mut self) { self.pending_ok = true; }
    fn action(&mut self, now: Instant, checked: bool) -> RefreshAction {
        if checked {
            let since = *self.checked_since.get_or_insert(now);
            if !self.recovered && now.saturating_duration_since(since) >= Duration::from_millis(engine::STUCK_CHECK_MS) {
                return RefreshAction::Recover;
            }
            return RefreshAction::WaitChecked;
        }
        self.checked_since = None;
        self.recovered = false;
        if self.pending_ok || now >= self.due {
            RefreshAction::Pair { after_ok: self.pending_ok }
        } else { RefreshAction::Idle }
    }
    fn pair_sent(&mut self, now: Instant) {
        self.pending_ok = false;
        self.due = now + self.interval;
    }
    fn recovery_sent(&mut self, now: Instant) {
        self.recovered = true;
        self.due = now + self.interval;
    }
    fn remaining_ms(&self, now: Instant) -> u128 { self.due.saturating_duration_since(now).as_millis() }
}
#[cfg(test)]
mod refresh_tests {
    use super::*;
    #[test] fn old_config_has_four_second_interval() {
        let t=Instant::now(); let mut c=RefreshClock::new(t,1000);
        assert_eq!(c.action(t+Duration::from_millis(3999),false),RefreshAction::Idle);
        assert_eq!(c.action(t+Duration::from_millis(4000),false),RefreshAction::Pair{after_ok:false});
        c.pair_sent(t+Duration::from_millis(4000));
        assert_eq!(c.action(t+Duration::from_millis(7999),false),RefreshAction::Idle);
    }
    #[test] fn checked_for_two_seconds_only_one_recovery() {
        let t=Instant::now(); let mut c=RefreshClock::new(t,4000);
        assert_eq!(c.action(t,true),RefreshAction::WaitChecked);
        assert_eq!(c.action(t+Duration::from_millis(1999),true),RefreshAction::WaitChecked);
        assert_eq!(c.action(t+Duration::from_millis(2000),true),RefreshAction::Recover);
        c.recovery_sent(t+Duration::from_millis(2000));
        assert_eq!(c.action(t+Duration::from_millis(9000),true),RefreshAction::WaitChecked);
        assert_eq!(c.action(t+Duration::from_millis(9001),false),RefreshAction::Pair{after_ok:false});
    }
    #[test] fn brief_match_does_not_recover() {
        let t=Instant::now(); let mut c=RefreshClock::new(t,4000);
        c.action(t,true); c.action(t+Duration::from_millis(1000),false);
        assert_eq!(c.action(t+Duration::from_millis(2000),true),RefreshAction::WaitChecked);
    }
    #[test] fn ok_pair_is_immediate_and_resets_timer() {
        let t=Instant::now(); let mut c=RefreshClock::new(t,4000);
        c.ok_clicked(); c.modal(); let now=t+Duration::from_millis(500);
        assert_eq!(c.action(now,false),RefreshAction::Pair{after_ok:true}); c.pair_sent(now);
        assert_eq!(c.action(now+Duration::from_millis(3999),false),RefreshAction::Idle);
        assert_eq!(c.action(now+Duration::from_millis(4000),false),RefreshAction::Pair{after_ok:false});
    }
    #[test] fn ok_pending_survives_stuck_checkbox_recovery() {
        let t=Instant::now(); let mut c=RefreshClock::new(t,4000);
        c.ok_clicked(); c.action(t,true);
        let now=t+Duration::from_secs(2);
        assert_eq!(c.action(now,true),RefreshAction::Recover); c.recovery_sent(now);
        assert_eq!(c.action(now+Duration::from_millis(20),false),RefreshAction::Pair{after_ok:true});
    }
    #[test] fn modal_interrupts_continuous_color_match() {
        let t=Instant::now(); let mut c=RefreshClock::new(t,4000);
        c.action(t,true); c.modal();
        assert_eq!(c.action(t+Duration::from_secs(3),true),RefreshAction::WaitChecked);
    }
}
fn process(target:Target,c:Config,regions:Vec<Region>,mode:Mode,s:Arc<Shared>)->Result<(),String>{let mut scanner=Scanner::new(c.slot_count as usize);let mut latch=Latch::default();let mut refresh=RefreshClock::new(Instant::now(),c.refresh_ms);let mut last=Instant::now();let mut after=0i64;let mut attempts=0u32;let mut last_valid=Instant::now();let mut modal_since:Option<Instant>=None;let n=c.slot_count as usize*2;let mut last_debug:Option<Instant>=None;let mut debug_seq=0u64;while !s.stop.load(Ordering::Acquire){let Some(p)=next(&s,after) else{if last.elapsed()>Duration::from_secs(3){return Err("No fresh frame for 3 seconds".into())}continue};last=Instant::now();let age=win::age_ms(p.ts);{let mut st=s.stats.lock().unwrap();st.received+=1;st.age_ms=age;}
 if !(-1.0..=500.0).contains(&age){ {let mut st=s.stats.lock().unwrap();st.rejected+=1;st.phase=format!("Frame rejected: age {age:.2} ms (QPC)");} if last_valid.elapsed()>Duration::from_secs(3){return Err(format!("No usable frame: QPC age {age:.2} ms"))}continue}last_valid=Instant::now();let start=Instant::now();let parts=engine::slices(&regions,&p.data).ok_or("Invalid payload")?;let rows=if matches!(mode,Mode::Preview|Mode::Inspect){scanner.scan(&c,&regions,&parts,false)}else{scanner.scan(&c,&regions,&parts,true)};let hit=rows.iter().find(|r|r.hit).map(|r|r.index);
 let cancel_match=matched(parts[n],c.cancel_color);let ok_match=matched(parts[n+1],c.ok_color);let update_match=matched(parts[n+3],c.update_color);
 {let mut st=s.stats.lock().unwrap();st.analyzed+=1;st.age_ms=age;st.scan_ms=start.elapsed().as_secs_f64()*1000.;st.rows=rows;st.current_colors=[engine::color(parts[n]),engine::color(parts[n+1]),engine::color(parts[n+2]),engine::color(parts[n+3])];st.modal=[cancel_match,ok_match];st.phase=if mode==Mode::Inspect {"ROI debug: read only".into()}else if !mode.clicks(){format!("Preview: no clicks | update checked={update_match}")}else{format!("Searching | refresh in {} ms",refresh.remaining_ms(Instant::now()))};}
 if mode==Mode::Inspect && last_debug.is_none_or(|t|t.elapsed()>=Duration::from_millis(250)) {
   debug_seq+=1;
   let snapshot=engine::debug_snapshot(&c,&regions,&parts,debug_seq).ok_or("Invalid diagnostic ROI")?;
   *s.debug.lock().unwrap()=Some(Arc::new(snapshot));last_debug=Some(Instant::now());
 }
 if !mode.clicks(){continue}
 let (visible,action)=latch.observe(cancel_match,ok_match);
 if visible{
   refresh.modal();
   let since=modal_since.get_or_insert_with(Instant::now);
   let which=if ok_match{"OK"}else{"Cancel"};
   s.stats.lock().unwrap().phase=format!("BLOCKED: {which} color matches; waiting for disappearance");
   if let Some(i)=action{tap(&target,if i==0{c.cancel}else{c.okey},&s,p.ts)?;if i==1{refresh.ok_clicked();}after=win::qpc_100ns();}
   if since.elapsed()>=Duration::from_millis(1500){return Err(format!("{which} still matches after 1.5 s. Check its separate color point and click receiver; no further clicks sent."))}
   continue
 }else{modal_since=None;}
 match refresh.action(Instant::now(),update_match) {
   RefreshAction::Pair{after_ok} => {
     s.stats.lock().unwrap().phase=if after_ok{"Refresh after OK: double click".into()}else{"Scheduled refresh: double click".into()};
     tap(&target,c.update,&s,p.ts)?;if !wait(&s,c.refresh_gap_ms){break}
     tap(&target,c.update,&s,p.ts)?;if !wait(&s,c.refresh_settle_ms){break}
     after=win::qpc_100ns();refresh.pair_sent(Instant::now());continue
   }
   RefreshAction::Recover => {
     s.stats.lock().unwrap().phase="Check box stuck >= 2 s: one recovery click".into();
     tap(&target,c.update,&s,p.ts)?;after=win::qpc_100ns();refresh.recovery_sent(Instant::now());continue
   }
   RefreshAction::WaitChecked => {
     s.stats.lock().unwrap().phase=if refresh.recovered{"Recovery sent; waiting for check color to disappear".into()}else{"Check color present; monitoring 2 s".into()};
     // Never toggle or buy while the check box remains in the unexpected state.
     continue
   }
   RefreshAction::Idle => {}
 }
 let Some(i)=hit else{continue};if mode==Mode::Live&&matched(parts[n+2],c.confirm_color){return Err("Confirmation color already visible before buy".into())}let mut buy=c.buy;buy[1]+=i as u32*c.slot_height;s.stats.lock().unwrap().phase=format!("Sending buy: slot {}",i+1);tap(&target,buy,&s,p.ts)?;let sent=win::qpc_100ns();let mut confirm_ts=p.ts;
 if mode==Mode::Turbo{if !wait(&s,c.confirm_wait_ms){break}}else{if !wait(&s,c.confirm_wait_ms){break}let deadline=Instant::now()+Duration::from_millis(1500);loop{if s.stop.load(Ordering::Acquire){return Ok(())}if Instant::now()>=deadline{return Err("Confirmation color not detected; stopped".into())}if let Some(post)=next(&s,sent){if let Some(v)=engine::slices(&regions,&post.data){if matched(v[n+2],c.confirm_color){confirm_ts=post.ts;break}}}}}
 for _ in 0..c.confirm_clicks{tap(&target,c.confirm,&s,confirm_ts)?;}after=win::qpc_100ns();attempts+=1;{let mut st=s.stats.lock().unwrap();st.attempts=attempts;st.last_action_ms=(after-p.ts) as f64/10000.;st.status=format!("Attempt {attempts}, slot {} (not verified)",i+1);}if c.max_attempts!=0&&attempts>=c.max_attempts{return Ok(())}if !wait(&s,c.after_confirm_ms){break}
 }Ok(())}
pub fn start(target:Target,mut c:Config,mode:Mode)->Result<Arc<Shared>,String>{target.check()?;c.refresh_ms=c.refresh_ms.max(engine::MIN_REFRESH_MS);if mode!=Mode::Camera{c.validate(target.w,target.h)?;}if mode==Mode::Live&&c.confirm_color.is_none(){return Err("Configure confirmation color".into())}let regions=if mode==Mode::Camera{vec![Region{x:0,y:0,w:target.w,h:target.h}]}else{engine::regions(&c)};if mode==Mode::Inspect && (regions.iter().any(|r|r.w>500||r.h>512||r.w as u64*r.h as u64>65_536)||regions.iter().map(|r|r.w as u64*r.h as u64).sum::<u64>()>500_000){return Err("ROI debug: max 500x512, 65536 pixels per region, 500000 total".into())}let s=Arc::new(Shared::default());s.status("Starting WGC...");let shared=s.clone();thread::spawn(move||{let s=shared;let flags=Flags{target:target.clone(),regions:regions.clone(),mode,shared:s.clone()};let window=Window::from_raw_hwnd(target.hwnd as *mut c_void);let interval=if c.default_interval{MinimumUpdateIntervalSettings::Default}else{MinimumUpdateIntervalSettings::Custom(Duration::ZERO)};let settings=Settings::new(window,CursorCaptureSettings::WithoutCursor,DrawBorderSettings::Default,SecondaryWindowSettings::Default,interval,DirtyRegionSettings::Default,ColorFormat::Bgra8,flags);match Capture::start_free_threaded(settings){Ok(control)=>{s.status(format!("Running {mode:?}"));let result=if mode==Mode::Camera{while !s.stop.load(Ordering::Acquire)&&!control.is_finished(){thread::sleep(Duration::from_millis(100));if let Err(e)=target.check(){s.status(e);break;}}Ok(())}else{process(target,c,regions,mode,s.clone())};s.request_stop();if let Err(e)=result{s.status(e)}else{let current=s.stats.lock().unwrap().status.clone();if current.starts_with("Running")||current.starts_with("Attempt"){s.status("Stopped");}}if !control.is_finished(){if let Err(e)=control.stop(){s.status(format!("WGC stop: {e:?}"));}}else{if let Err(e)=control.wait(){s.status(format!("WGC: {e:?}"));}}},Err(e)=>s.status(format!("WGC: {e:?}. Try Default interval."))}s.done.store(true,Ordering::Release);});Ok(s)}
