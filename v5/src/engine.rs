use serde::{Serialize, Deserialize};
use image::GrayImage;
use imageproc::{edges::canny, contours::{find_contours, BorderType, Contour}};

pub const MIN_REFRESH_MS: u64 = 4000;
pub const STUCK_CHECK_MS: u64 = 2000;
pub type Pt = [u32; 2];
pub const KEYS: [&str; 12] = ["top","bottom","buy","confirm","update","cancel","okey","buy_check","confirm_check","update_check","cancel_check","okey_check"];
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub top: Pt, pub bottom: Pt, pub buy: Pt, pub confirm: Pt, pub update: Pt, pub cancel: Pt, pub okey: Pt,
    pub buy_check: Option<Pt>, pub confirm_check: Option<Pt>, pub update_check: Option<Pt>, pub cancel_check: Option<Pt>, pub okey_check: Option<Pt>,
    pub slot_count: u32, pub slot_height: u32, pub contours: u32, pub canny_low: u32, pub canny_high: u32, pub min_contour_area: f64,
    pub buy_color_max: u32, pub confirm_color: Option<u32>, pub update_color: Option<u32>, pub cancel_color: Option<u32>, pub ok_color: Option<u32>,
    pub refresh_ms: u64, pub confirm_wait_ms: u64, pub confirm_clicks: u32, pub after_confirm_ms: u64, pub refresh_gap_ms: u64, pub refresh_settle_ms: u64, pub max_attempts: u32,
    pub default_interval: bool,
    pub rgb_canny: bool,
}
impl Default for Config {
    fn default() -> Self { Self { top:[615,238],bottom:[638,259],buy:[915,247],confirm:[520,603],update:[303,202],cancel:[40,83],okey:[488,575],buy_check:None,confirm_check:None,update_check:None,cancel_check:None,okey_check:None,slot_count:13,slot_height:50,contours:1,canny_low:80,canny_high:160,min_contour_area:0.,buy_color_max:14015725,confirm_color:Some(15967540),update_color:Some(15724784),cancel_color:Some(16711422),ok_color:Some(15593975),refresh_ms:4000,confirm_wait_ms:80,confirm_clicks:1,after_confirm_ms:100,refresh_gap_ms:20,refresh_settle_ms:100,max_attempts:1,default_interval:false,rgb_canny:false } }
}
impl Config {
    pub fn point(&self,k:usize)->Pt { match k {0=>self.top,1=>self.bottom,2=>self.buy,3=>self.confirm,4=>self.update,5=>self.cancel,6=>self.okey,7=>self.buy_check.unwrap_or(self.buy),8=>self.confirm_check.unwrap_or(self.confirm),9=>self.update_check.unwrap_or(self.update),10=>self.cancel_check.unwrap_or(self.cancel),_=>self.okey_check.unwrap_or(self.okey)} }
    pub fn set_point(&mut self,k:usize,p:Pt) { match k {0=>self.top=p,1=>self.bottom=p,2=>self.buy=p,3=>self.confirm=p,4=>self.update=p,5=>self.cancel=p,6=>self.okey=p,7=>self.buy_check=Some(p),8=>self.confirm_check=Some(p),9=>self.update_check=Some(p),10=>self.cancel_check=Some(p),_=>self.okey_check=Some(p)} }
    pub fn set_color(&mut self,k:usize,c:u32) { match k {3|8=>self.confirm_color=Some(c),4|9=>self.update_color=Some(c),5|10=>self.cancel_color=Some(c),6|11=>self.ok_color=Some(c),_=>{}} }
    pub fn turbo(&mut self) { self.confirm_wait_ms=5; self.confirm_clicks=3; self.after_confirm_ms=10; self.refresh_gap_ms=5; self.refresh_settle_ms=0; self.max_attempts=0; }
    pub fn validate(&self,w:u32,h:u32)->Result<(),String> {
        if !(1..=50).contains(&self.slot_count) || self.slot_height==0 || self.slot_height>16384 {return Err("Invalid slot count / height".into())}
        if self.top[0]>=self.bottom[0] || self.top[1]>=self.bottom[1] {return Err("Invalid ROI corners".into())}
        for k in 0..KEYS.len() { let p=self.point(k); if p[0]>=w || p[1]>=h {return Err(format!("{} outside client {}x{}",KEYS[k],w,h))} }
        let d=(self.slot_count-1)*self.slot_height;
        for k in [0,1,2,7] {if self.point(k)[1].checked_add(d).is_none_or(|y|y>=h) {return Err(format!("Last {} outside client",KEYS[k]))}}
        if self.canny_low>self.canny_high || self.canny_high>255 || !self.min_contour_area.is_finite() || self.min_contour_area<0. {return Err("Invalid Canny/area".into())}
        if self.refresh_ms<1000 || self.refresh_ms>60000 || !(1..=3).contains(&self.confirm_clicks) || [self.confirm_wait_ms,self.after_confirm_ms,self.refresh_gap_ms,self.refresh_settle_ms].iter().any(|&x|x>10000) {return Err("Invalid timing".into())}
        if self.buy_color_max>0xffffff || [self.confirm_color,self.update_color,self.cancel_color,self.ok_color].into_iter().flatten().any(|x|x>0xffffff) {return Err("Invalid color".into())}
        Ok(())
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Region {pub x:u32,pub y:u32,pub w:u32,pub h:u32}
impl Region { pub fn pixel(p:Pt)->Self{Self{x:p[0],y:p[1],w:1,h:1}} pub fn bytes(self)->usize{self.w as usize*self.h as usize*4} }
// Layout: pairs of ROI/buy-color, then cancel, OK, confirm, update pixels.
pub fn regions(c:&Config)->Vec<Region>{ let mut v=Vec::new(); for i in 0..c.slot_count{let d=i*c.slot_height; v.push(Region{x:c.top[0],y:c.top[1]+d,w:c.bottom[0]-c.top[0],h:c.bottom[1]-c.top[1]});let mut p=c.point(7);p[1]+=d;v.push(Region::pixel(p));} for k in [10,11,8,9]{v.push(Region::pixel(c.point(k)))} v }
pub fn color(b:&[u8])->u32{u32::from(b[2])<<16|u32::from(b[1])<<8|u32::from(b[0])}
pub fn slices<'a>(regions:&[Region],data:&'a [u8])->Option<Vec<&'a [u8]>>{let mut at=0usize;let mut out=Vec::with_capacity(regions.len());for r in regions{let end=at.checked_add(r.bytes())?;out.push(data.get(at..end)?);at=end;} (at==data.len()).then_some(out)}
#[derive(Clone,Debug)]
pub struct Row {pub index:usize,pub count:u32,pub color:u32,pub hit:bool}
#[derive(Default)]
struct Cache { bytes:Vec<u8>, count:u32 }
pub struct Scanner { cache:Vec<Cache> }
impl Scanner {
    pub fn new(n:usize)->Self{Self{cache:(0..n).map(|_|Cache::default()).collect()}}
    pub fn scan(&mut self,c:&Config,r:&[Region],parts:&[&[u8]],first:bool)->Vec<Row>{let mut rows=Vec::new(); for i in 0..c.slot_count as usize{let col=color(parts[2*i+1]);let roi=parts[2*i]; let mut count=0; if !first || col<c.buy_color_max {let cache=&mut self.cache[i]; if cache.bytes!=roi { cache.count=count_contours(roi,r[2*i],c); cache.bytes.clear();cache.bytes.extend_from_slice(roi); }count=cache.count; } let hit=count>c.contours && col<c.buy_color_max;rows.push(Row{index:i,count,color:col,hit});if first&&hit{break;}} rows}
}
// The diagnostic and normal scanner use exactly the same grayscale conversion,
// Canny implementation and contour acceptance predicate.
fn grayscale(b:&[u8],r:Region)->Option<GrayImage> {
    let gray=b.chunks_exact(4).map(|p|((29*u32::from(p[0])+150*u32::from(p[1])+77*u32::from(p[2])+128)>>8) as u8).collect::<Vec<_>>();
    GrayImage::from_raw(r.w,r.h,gray)
}
// Experimental colour-aware Canny: preserve chromatic edges that have little
// luminance contrast. A single union mask is passed to the existing contour filter.
// Legacy grayscale mode remains the default; both scanner and debug share this.
fn edge_map(b:&[u8],r:Region,c:&Config,gray:&GrayImage)->GrayImage {
    if r.w<3 || r.h<3 {return GrayImage::new(r.w,r.h)}
    let low=c.canny_low as f32; let high=c.canny_high as f32;
    if !c.rgb_canny {return canny(gray,low,high)}
    let mut result=GrayImage::new(r.w,r.h);
    for channel in 0..3 {
        let values=b.chunks_exact(4).map(|p|p[channel]).collect::<Vec<_>>();
        if let Some(img)=GrayImage::from_raw(r.w,r.h,values) {
            let edges=canny(&img,low,high);
            for (dst,src) in result.pixels_mut().zip(edges.as_raw()) { dst.0[0]=dst.0[0].max(*src); }
        }
    }
    result
}
fn accepted(t:&Contour<i32>,c:&Config)->bool {
    if t.border_type!=BorderType::Outer || t.parent.is_some(){return false}
    let p=&t.points;
    let twice:i64=p.iter().zip(p.iter().cycle().skip(1)).take(p.len()).map(|(a,b)|a.x as i64*b.y as i64-a.y as i64*b.x as i64).sum();
    twice.abs() as f64/2.>=c.min_contour_area
}
fn count_contours(b:&[u8],r:Region,c:&Config)->u32 {
    if r.w<3 || r.h<3 {return 0}
    let Some(img)=grayscale(b,r) else{return 0};
    let e=edge_map(b,r,c,&img);
    find_contours::<i32>(&e).iter().filter(|t|accepted(t,c)).count() as u32
}

// Four side-by-side panels, with a two-pixel separator. The overlay marks
// rejected contour points red and accepted contour points green (green wins).
#[derive(Debug)]
pub struct DebugRow {
    pub region:Region, pub total:usize, pub kept:usize, pub nested_or_hole:usize,
    pub too_small:usize, pub edge_pixels:usize, pub rgb:u32, pub rgba:Vec<u8>,
}
impl DebugRow {pub fn width(&self)->usize {self.region.w as usize*4+6}}
#[derive(Debug)]
pub struct DebugSnapshot {pub seq:u64,pub rows:Vec<DebugRow>,pub threshold:u32,pub color_max:u32,pub low:u32,pub high:u32,pub rgb_canny:bool}

pub fn debug_row(b:&[u8],r:Region,c:&Config,rgb:u32)->Option<DebugRow> {
    if b.len()!=r.bytes() || r.w==0 || r.h==0 || r.w as u64*r.h as u64>65_536 {return None}
    let img=grayscale(b,r)?;
    let edges=edge_map(b,r,c,&img);
    let contours=find_contours::<i32>(&edges);
    let total=contours.len();let mut kept=0;let mut nested_or_hole=0;let mut too_small=0;
    let w=r.w as usize;let h=r.h as usize;let pitch=w*4+6;
    let mut rgba=vec![0u8;pitch*h*4];
    for px in rgba.chunks_exact_mut(4){px.copy_from_slice(&[35,45,59,255]);}
    for y in 0..h {for x in 0..w {
        let i=y*w+x;let src=&b[i*4..i*4+4];let original=[src[2],src[1],src[0],255];
        let g=img.as_raw()[i];let e=edges.as_raw()[i];
        for (panel,pixel) in [original,[g,g,g,255],[e,e,e,255],original].into_iter().enumerate(){
            let j=(y*pitch+panel*(w+2)+x)*4;rgba[j..j+4].copy_from_slice(&pixel);
        }
    }}
    for t in &contours {
        if accepted(t,c){kept+=1;}else if t.border_type!=BorderType::Outer||t.parent.is_some(){nested_or_hole+=1;}else{too_small+=1;}
    }
    for keep in [false,true] {for t in &contours {
        if accepted(t,c)!=keep{continue}
        let col=if keep{[70,235,140,255]}else{[245,85,92,255]};
        for pt in &t.points {if pt.x>=0&&pt.y>=0&&(pt.x as usize)<w&&(pt.y as usize)<h{
            let i=(pt.y as usize*pitch+3*(w+2)+pt.x as usize)*4;rgba[i..i+4].copy_from_slice(&col);
        }}
    }}
    Some(DebugRow{region:r,total,kept,nested_or_hole,too_small,edge_pixels:edges.as_raw().iter().filter(|&&v|v!=0).count(),rgb,rgba})
}
pub fn debug_snapshot(c:&Config,r:&[Region],parts:&[&[u8]],seq:u64)->Option<DebugSnapshot> {
    let mut rows=Vec::with_capacity(c.slot_count as usize);
    for i in 0..c.slot_count as usize {rows.push(debug_row(parts[2*i],r[2*i],c,color(parts[2*i+1]))?);}
    Some(DebugSnapshot{seq,rows,threshold:c.contours,color_max:c.buy_color_max,low:c.canny_low,high:c.canny_high,rgb_canny:c.rgb_canny})
}
#[cfg(test)] mod debug_tests {
    use super::*;
    #[test] fn diagnostic_matches_scanner_on_blank_and_pattern() {
        let c=Config::default();let r=Region{x:10,y:20,w:23,h:21};
        for pattern in [false,true] {
            let mut data=vec![0;r.bytes()];for p in data.chunks_exact_mut(4){p[3]=255;}
            if pattern{for y in 5..16 {for x in 5..18 {let i=(y*23+x)*4;data[i..i+3].fill(255);}}}
            let d=debug_row(&data,r,&c,0x839aca).unwrap();
            assert_eq!(d.kept,count_contours(&data,r,&c) as usize);
            assert_eq!(d.total,d.kept+d.nested_or_hole+d.too_small);
            assert_eq!(d.rgba.len(),d.width()*r.h as usize*4);
            if !pattern{assert_eq!(d.edge_pixels,0);assert_eq!(d.kept,0);}
        }
    }
    #[test] fn diagnostic_preserves_original_color_and_location() {
        let c=Config::default();let r=Region{x:615,y:238,w:3,h:3};let mut data=vec![0;r.bytes()];data[..4].copy_from_slice(&[11,22,33,255]);
        let d=debug_row(&data,r,&c,0).unwrap();assert_eq!(&d.rgba[..4],&[33,22,11,255]);assert_eq!(d.region,r);
        assert!(debug_row(&data[..4],r,&c,0).is_none());
    }
}
#[derive(Default)]
pub struct Latch {held:[bool;2]}
impl Latch {pub fn observe(&mut self,cancel:bool,ok:bool)->(bool,Option<usize>){let v=[cancel,ok];for (i,&shown) in v.iter().enumerate(){if !shown{self.held[i]=false;}}for i in [1,0]{if v[i]{if !self.held[i]{self.held[i]=true;return (true,Some(i))}return(true,None)}}(false,None)}}
#[cfg(test)] mod tests {use super::*;
#[test]fn config(){let c:Config=serde_json::from_str(include_str!("../config.json")).unwrap();assert!(c.validate(1029,966).is_ok());assert!(c.validate(500,500).is_err());assert_eq!(regions(&c).iter().map(|r|r.bytes()).sum::<usize>(),25184);}
#[test]fn rgb(){assert_eq!(color(&[0x33,0x22,0x11,0xff]),0x112233)}
#[test]fn latch(){let mut l=Latch::default();assert_eq!(l.observe(true,false),(true,Some(0)));assert_eq!(l.observe(true,false),(true,None));assert_eq!(l.observe(false,false),(false,None));assert_eq!(l.observe(true,false),(true,Some(0)));}
#[test]fn turbo(){let mut c=Config::default();c.turbo();assert_eq!(c.max_attempts,0);assert_eq!(c.confirm_clicks,3);}
#[test]fn blank(){let c=Config::default();let r=regions(&c);let data=vec![0;r.iter().map(|x|x.bytes()).sum()];let p=slices(&r,&data).unwrap();let rows=Scanner::new(c.slot_count as usize).scan(&c,&r,&p,false);assert!(rows.iter().all(|r|!r.hit&&r.count==0));assert!(slices(&r,&data[..10]).is_none());}
#[test]fn independent_check(){let mut c=Config::default();let click=c.cancel;c.set_point(10,[55,99]);assert_eq!(c.point(10),[55,99]);assert_eq!(c.cancel,click);}
}

#[cfg(test)] mod rgb_tests {
    use super::*;
    #[test] fn chromatic_boundary_survives_equal_luminance() {
        let r=Region{x:0,y:0,w:40,h:40};let mut c=Config::default();
        let mut b=vec![0;r.bytes()];
        for (i,p) in b.chunks_exact_mut(4).enumerate(){
            // Gray conversion gives 29 for both colors.
            p.copy_from_slice(if i%40<20 {&[255,0,0,255]}else{&[0,0,96,255]});
        }
        let gray=grayscale(&b,r).unwrap();
        assert!(gray.as_raw().iter().all(|&x|x==29));
        assert!(edge_map(&b,r,&c,&gray).as_raw().iter().all(|&x|x==0));
        c.rgb_canny=true;
        assert!(edge_map(&b,r,&c,&gray).as_raw().iter().any(|&x|x>0));
        assert_eq!(debug_row(&b,r,&c,0).unwrap().kept,count_contours(&b,r,&c) as usize);
    }
    #[test] fn flat_color_has_no_edges() {
        let r=Region{x:0,y:0,w:23,h:21};let mut c=Config::default();c.rgb_canny=true;
        let b=vec![70;r.bytes()];let gray=grayscale(&b,r).unwrap();
        assert!(edge_map(&b,r,&c,&gray).as_raw().iter().all(|&x|x==0));
    }
    #[test] fn buy_sample_does_not_change_threshold() {
        let mut c=Config::default();let before=c.buy_color_max;
        c.set_color(2,0x839aca);c.set_color(7,0x839aca);
        assert_eq!(before,c.buy_color_max);
    }
}
