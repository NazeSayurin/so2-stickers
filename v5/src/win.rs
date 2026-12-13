//! Minimal Win32 wrapper. All input is restricted to the selected LDPlayer window tree.
#![allow(non_snake_case)]
use std::{ffi::c_void, path::Path};
use crate::engine::Pt;
pub type Hwnd=isize;
#[repr(C)] #[derive(Default,Clone,Copy)] struct Rect{left:i32,top:i32,right:i32,bottom:i32}
#[repr(C)] #[derive(Default,Clone,Copy)] struct Point{x:i32,y:i32}
#[link(name="user32")] unsafe extern "system" {
    fn EnumWindows(cb:unsafe extern "system" fn(Hwnd,isize)->i32,arg:isize)->i32;
    fn EnumChildWindows(hwnd:Hwnd,cb:unsafe extern "system" fn(Hwnd,isize)->i32,arg:isize)->i32;
    fn IsWindow(hwnd:Hwnd)->i32; fn IsWindowVisible(hwnd:Hwnd)->i32; fn IsIconic(hwnd:Hwnd)->i32; fn IsChild(parent:Hwnd,child:Hwnd)->i32;
    fn GetWindowTextW(hwnd:Hwnd,text:*mut u16,max:i32)->i32; fn GetClassNameW(hwnd:Hwnd,text:*mut u16,max:i32)->i32;
    fn GetWindowThreadProcessId(hwnd:Hwnd,pid:*mut u32)->u32;
    fn GetClientRect(hwnd:Hwnd,rect:*mut Rect)->i32;fn GetWindowRect(hwnd:Hwnd,rect:*mut Rect)->i32;
    fn ClientToScreen(hwnd:Hwnd,point:*mut Point)->i32;fn ScreenToClient(hwnd:Hwnd,point:*mut Point)->i32;
    fn ChildWindowFromPointEx(hwnd:Hwnd,point:Point,flags:u32)->Hwnd;
    fn PostMessageW(hwnd:Hwnd,msg:u32,wparam:usize,lparam:isize)->i32;
}
#[link(name="kernel32")] unsafe extern "system" {
    fn OpenProcess(access:u32,inherit:i32,pid:u32)->isize;fn CloseHandle(handle:isize)->i32;
    fn QueryFullProcessImageNameW(handle:isize,flags:u32,path:*mut u16,size:*mut u32)->i32;
    fn QueryPerformanceCounter(value:*mut i64)->i32;fn QueryPerformanceFrequency(value:*mut i64)->i32;
}
#[link(name="dwmapi")] unsafe extern "system" {fn DwmGetWindowAttribute(hwnd:Hwnd,attribute:u32,out:*mut c_void,size:u32)->i32;}
fn pid(h:Hwnd)->u32{let mut p=0;unsafe{GetWindowThreadProcessId(h,&mut p)};p}
fn process_path(h:Hwnd)->Option<String>{unsafe{let p=OpenProcess(0x1000,0,pid(h));if p==0{return None}let mut path=vec![0u16;32768];let mut n=path.len() as u32;let ok=QueryFullProcessImageNameW(p,0,path.as_mut_ptr(),&mut n);CloseHandle(p);if ok==0{return None}Some(String::from_utf16_lossy(&path[..n as usize]).to_lowercase())}}
fn is_ld(h:Hwnd)->bool{process_path(h).is_some_and(|p|{let name=Path::new(&p).file_name().and_then(|s|s.to_str()).unwrap_or("");matches!(name,"dnplayer.exe"|"ldplayer.exe"|"ldplayer9.exe"|"ldplayer14.exe")||p.contains("ldplayer")&&(name.contains("player")||name.starts_with("ld"))})}
#[derive(Clone,Debug)]pub struct Choice{pub h:Hwnd,pub label:String}
unsafe extern "system" fn enum_cb(h:Hwnd,arg:isize)->i32{let list=unsafe{&mut *(arg as *mut Vec<Choice>)};if unsafe{IsWindowVisible(h)}!=0&&is_ld(h){let mut b=[0u16;512];let n=unsafe{GetWindowTextW(h,b.as_mut_ptr(),512)};if n>0{list.push(Choice{h,label:format!("0x{h:X} | {}",String::from_utf16_lossy(&b[..n as usize]))})}}1}
pub fn windows()->Vec<Choice>{let mut v=Vec::new();unsafe{EnumWindows(enum_cb,&mut v as *mut Vec<Choice> as isize)};v}
unsafe extern "system" fn child_cb(h:Hwnd,arg:isize)->i32{if unsafe{IsWindowVisible(h)}!=0{if let Ok((w,ht))=size(h){let list=unsafe{&mut *(arg as *mut Vec<Choice>)};let mut b=[0u16;256];let n=unsafe{GetClassNameW(h,b.as_mut_ptr(),256)}.max(0) as usize;list.push(Choice{h,label:format!("0x{h:X} | {} | {w}x{ht}",String::from_utf16_lossy(&b[..n]))})}}1}
pub fn children(h:Hwnd)->Vec<Choice>{let mut v=vec![Choice{h:0,label:"Auto".into()},Choice{h,label:"Main window".into()}];unsafe{EnumChildWindows(h,child_cb,&mut v as *mut Vec<Choice> as isize)};v}
fn size(h:Hwnd)->Result<(u32,u32),String>{let mut r=Rect::default();if unsafe{GetClientRect(h,&mut r)}==0||r.right<=0||r.bottom<=0{Err("Invalid client rect".into())}else{Ok((r.right as u32,r.bottom as u32))}}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Geometry{pub fw:u32,pub fh:u32,pub dx:u32,pub dy:u32,pub w:u32,pub h:u32}
fn geometries(h:Hwnd)->Result<Vec<Geometry>,String>{let (w,ht)=size(h)?;let mut p=Point::default();if unsafe{ClientToScreen(h,&mut p)}==0{return Err("ClientToScreen failed".into())}let mut out=Vec::new();let mut a=Rect::default();let mut b=Rect::default();let ok_a=unsafe{DwmGetWindowAttribute(h,9,&mut a as *mut _ as *mut c_void,std::mem::size_of::<Rect>() as u32)}==0;let ok_b=unsafe{GetWindowRect(h,&mut b)}!=0;for r in [ok_a.then_some(a),ok_b.then_some(b)].into_iter().flatten(){let fw=r.right-r.left;let fh=r.bottom-r.top;let dx=p.x-r.left;let dy=p.y-r.top;if dx>=0&&dy>=0&&fw>=dx+w as i32&&fh>=dy+ht as i32{let g=Geometry{fw:fw as u32,fh:fh as u32,dx:dx as u32,dy:dy as u32,w,h:ht};if !out.contains(&g){out.push(g)}}}if out.is_empty(){Err("Cannot map WGC to client".into())}else{Ok(out)}}
#[derive(Clone)]pub struct Target{pub hwnd:Hwnd,pub child:Hwnd,owner:u32,pub geometry:Vec<Geometry>,pub w:u32,pub h:u32}
impl Target{
    pub fn new(hwnd:Hwnd,child:Hwnd)->Result<Self,String>{if !is_ld(hwnd){return Err("Select an LDPlayer window".into())}let (w,h)=size(hwnd)?;let t=Self{hwnd,child,owner:pid(hwnd),geometry:geometries(hwnd)?,w,h};t.check()?;Ok(t)}
    pub fn check(&self)->Result<(),String>{unsafe{if IsWindow(self.hwnd)==0||IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0||pid(self.hwnd)!=self.owner{return Err("LDPlayer closed, minimized or changed".into())}}if size(self.hwnd)?!=(self.w,self.h){return Err("Client size changed; recalibrate".into())}let g=geometries(self.hwnd)?;if !self.geometry.iter().all(|x|g.contains(x)){return Err("Window bounds changed; recalibrate".into())}Ok(())}
    pub fn tap(&self,p:Pt,stop:&std::sync::atomic::AtomicBool)->Result<String,String>{use std::sync::atomic::Ordering;if stop.load(Ordering::Acquire){return Err("Stopped".into())}self.check()?;if p[0]>=self.w||p[1]>=self.h{return Err("Click outside client".into())}unsafe{let mut screen=Point{x:p[0] as i32,y:p[1] as i32};if ClientToScreen(self.hwnd,&mut screen)==0{return Err("ClientToScreen failed".into())}let mut h=if self.child==0{self.hwnd}else{self.child};if self.child==0{for _ in 0..16{let mut local=screen;if ScreenToClient(h,&mut local)==0{return Err("ScreenToClient failed".into())}let ch=ChildWindowFromPointEx(h,local,7);if ch==0||ch==h{break}h=ch;}}if IsWindow(h)==0||(h!=self.hwnd&&IsChild(self.hwnd,h)==0){return Err("Click target is not LDPlayer child".into())}let mut p=screen;if ScreenToClient(h,&mut p)==0{return Err("ScreenToClient failed".into())}let (w,ht)=size(h)?;if p.x<0||p.y<0||p.x as u32>=w.min(32768)||p.y as u32>=ht.min(32768){return Err("Click outside selected child".into())}let lp=(p.x|(p.y<<16)) as isize;if stop.load(Ordering::Acquire){return Err("Stopped".into())}if PostMessageW(h,0x0200,0,lp)==0||PostMessageW(h,0x0201,1,lp)==0{return Err("PostMessage failed".into())}if PostMessageW(h,0x0202,0,lp)==0{return Err("PostMessage button up failed".into())}Ok(format!("HWND 0x{h:X} client ({}, {})",p.x,p.y))}}
}
pub fn qpc_100ns()->i64{let(mut t,mut f)=(0i64,0i64);unsafe{if QueryPerformanceCounter(&mut t)==0||QueryPerformanceFrequency(&mut f)==0||f<=0{return 0}}((t as i128*10_000_000)/f as i128) as i64}
pub fn age_ms(ts:i64)->f64{(qpc_100ns()-ts) as f64/10_000.}
