use eframe::egui::{self,Color32,ColorImage,RichText,TextureHandle,TextureOptions,Vec2};
use crate::{capture::{self,Mode,Shared,Picture,Stats},engine::{self,Config,Pt,KEYS},win::{self,Choice,Target}};
use std::{path::PathBuf,sync::{Arc,atomic::Ordering},time::{Duration,Instant}};

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab { Picker, Coordinates, Detection, Timing }

pub struct App{debug_snapshot:Option<Arc<engine::DebugSnapshot>>,debug_textures:Vec<TextureHandle>,debug_freeze:bool,tab:SettingsTab,show_settings:bool,show_regions:bool,c:Config,path:PathBuf,windows:Vec<Choice>,children:Vec<Choice>,hwnd:isize,child:isize,session:Option<Arc<Shared>>,mode:Mode,notice:String,allow:bool,selected:usize,hover:Option<Pt>,picked:Option<Pt>,frozen:bool,picture:Option<Picture>,texture:Option<TextureHandle>,last_seq:u64,zoom:f32,metrics_at:Instant,counts:(u64,u64,u64),rates:(f64,f64,f64)}
impl App{
 pub fn new(cc:&eframe::CreationContext<'_>)->Self{apply_theme(&cc.egui_ctx);let path=std::env::current_exe().ok().and_then(|p|p.parent().map(|p|p.join("config.json"))).unwrap_or_else(||PathBuf::from("config.json"));let (mut c,notice)=match std::fs::read_to_string(&path){Ok(s)=>match serde_json::from_str(&s){Ok(c)=>(c,"Config loaded".into()),Err(e)=>(Config::default(),format!("Invalid config: {e}; defaults in memory"))},Err(_)=>(Config::default(),"Using defaults; save to create config.json".into())};c.refresh_ms=c.refresh_ms.max(engine::MIN_REFRESH_MS);let mut a=Self{debug_snapshot:None,debug_textures:vec![],debug_freeze:false,tab:SettingsTab::Picker,show_settings:true,show_regions:true,c,path,windows:vec![],children:vec![],hwnd:0,child:0,session:None,mode:Mode::Camera,notice,allow:false,selected:0,hover:None,picked:None,frozen:false,picture:None,texture:None,last_seq:0,zoom:18.,metrics_at:Instant::now(),counts:(0,0,0),rates:(0.,0.,0.)};a.refresh_windows();a}
 fn running(&self)->bool{self.session.as_ref().is_some_and(|s|!s.done.load(Ordering::Acquire))}
 fn refresh_windows(&mut self){self.windows=win::windows();if !self.windows.iter().any(|w|w.h==self.hwnd){self.hwnd=self.windows.first().map_or(0,|w|w.h);self.child=0;}self.refresh_children();}
 fn refresh_children(&mut self){self.children=if self.hwnd==0{vec![]}else{win::children(self.hwnd)};if !self.children.iter().any(|w|w.h==self.child){self.child=0;}}
 fn start(&mut self,m:Mode){if self.running(){self.notice="Stop current session first".into();return}if matches!(m,Mode::Live|Mode::Turbo)&&!self.allow{self.notice="Enable the purchase risk acknowledgement first".into();return}let mut c=self.c.clone();if m==Mode::Turbo{c.turbo();}match Target::new(self.hwnd,self.child).and_then(|t|capture::start(t,c,m)){Ok(s)=>{self.session=Some(s);self.mode=m;self.debug_snapshot=None;self.debug_textures.clear();self.debug_freeze=false;if m==Mode::Inspect{self.allow=false;}self.show_settings=m==Mode::Camera;if m==Mode::Camera{self.tab=SettingsTab::Picker;}self.notice.clear();self.frozen=false;self.picture=None;self.texture=None;self.hover=None;self.picked=None;self.last_seq=0;self.metrics_at=Instant::now();self.counts=(0,0,0);self.rates=(0.,0.,0.);},Err(e)=>self.notice=e}}
 fn stop(&self){if let Some(s)=&self.session{s.request_stop();}}
 fn test_click(&mut self){
  if self.running(){return}
  let Some(p)=self.picked else{self.notice="Camera: click a safe, non-purchase control to select it, then STOP".into();return};
  let Some(im)=self.picture.as_ref() else{self.notice="Select a pixel in Camera first".into();return};
  let result=Target::new(self.hwnd,self.child).and_then(|t|{if (t.w,t.h)!=(im.w,im.h){return Err("Window resized; capture again".into())}let stop=std::sync::atomic::AtomicBool::new(false);t.tap(p,&stop)});
  self.notice=match result{Ok(detail)=>format!("Test: messages queued to {detail}; verify visual response in LDPlayer"),Err(e)=>format!("Test failed: {e}")};
 }
 fn save(&mut self){match serde_json::to_string_pretty(&self.c){Ok(json)=>{let r=std::fs::write(&self.path,json);self.notice=match r{Ok(())=>format!("Saved {}",self.path.display()),Err(e)=>e.to_string()};},Err(e)=>self.notice=e.to_string()}}
 fn color_at(&self,p:Pt)->Option<u32>{let im=self.picture.as_ref()?;if p[0]>=im.w||p[1]>=im.h{return None}let i=(p[1] as usize*im.w as usize+p[0] as usize)*4;Some(engine::color(&im.data[i..i+4]))}
 fn sync(&mut self,ctx:&egui::Context)->Stats{let Some(s)=&self.session else{return Stats::default()};let st=s.stats.lock().unwrap().clone();let dt=self.metrics_at.elapsed().as_secs_f64();if dt>=1.{self.rates=((st.captured-self.counts.0)as f64/dt,(st.analyzed-self.counts.1)as f64/dt,(st.dropped-self.counts.2)as f64/dt);self.counts=(st.captured,st.analyzed,st.dropped);self.metrics_at=Instant::now();}if !self.frozen{let p=s.picture.lock().unwrap().clone();if let Some(p)=p{if p.seq!=self.last_seq{let mut rgba=Vec::with_capacity(p.data.len());for b in p.data.chunks_exact(4){rgba.extend_from_slice(&[b[2],b[1],b[0],255]);}let im=ColorImage::from_rgba_unmultiplied([p.w as usize,p.h as usize],&rgba);if let Some(t)=&mut self.texture{t.set(im,TextureOptions::NEAREST);}else{self.texture=Some(ctx.load_texture("ldplayer",im,TextureOptions::NEAREST));}self.last_seq=p.seq;self.picture=Some(p);}}}st}
 fn pixel_editor(&mut self,ui:&mut egui::Ui){ui.heading("Pixel picker");ui.label("Hover the preview; click to lock. Use the zoom grid for precision.");ui.checkbox(&mut self.frozen,"Freeze preview");ui.add(egui::Slider::new(&mut self.zoom,10.0..=26.0).text("Zoom"));let p=self.picked.or(self.hover);if let (Some(p),Some(c))=(p,p.and_then(|p|self.color_at(p))){ui.horizontal(|ui|{let cc=Color32::from_rgb((c>>16)as u8,(c>>8)as u8,c as u8);let(rect,_)=ui.allocate_exact_size(Vec2::splat(24.),egui::Sense::hover());ui.painter().rect_filled(rect,3.,cc);ui.monospace(format!("{}, {} | #{c:06X} | {c}",p[0],p[1]));});let cell=self.zoom.min((ui.available_width()/9.).max(1.));let(rect,response)=ui.allocate_exact_size(Vec2::splat(cell*9.),egui::Sense::click());for y in 0..9{for x in 0..9{let px=p[0] as i64+x as i64-4;let py=p[1] as i64+y as i64-4;let col=if px<0||py<0{None}else{self.color_at([px as u32,py as u32])};let color=col.map_or(Color32::BLACK,|c|Color32::from_rgb((c>>16)as u8,(c>>8)as u8,c as u8));let a=rect.min+Vec2::new(x as f32*cell,y as f32*cell);ui.painter().rect_filled(egui::Rect::from_min_size(a,Vec2::splat(cell-1.)),0.,color);}}let center=egui::Rect::from_min_size(rect.min+Vec2::splat(cell*4.),Vec2::splat(cell-1.));ui.painter().rect_stroke(center,0.,egui::Stroke::new(2.,Color32::WHITE),egui::StrokeKind::Inside);if response.clicked(){if let Some(pos)=response.interact_pointer_pos(){let d=pos-rect.min;let px=p[0] as i64+(d.x/cell).floor() as i64-4;let py=p[1] as i64+(d.y/cell).floor() as i64-4;if px>=0&&py>=0&&self.color_at([px as u32,py as u32]).is_some(){self.picked=Some([px as u32,py as u32]);}}}ui.horizontal_wrapped(|ui|{if ui.button("Unlock").clicked(){self.picked=None;}if ui.button("Copy XY").clicked(){ui.ctx().copy_text(format!("{},{}",p[0],p[1]));}if ui.button("Copy RGB").clicked(){ui.ctx().copy_text(c.to_string());}});egui::ComboBox::from_id_salt("picker_key").selected_text(KEYS[self.selected]).show_ui(ui,|ui|{for (i,k) in KEYS.iter().enumerate(){ui.selectable_value(&mut self.selected,i,*k);}});let editable=!self.running()||self.mode==Mode::Camera;ui.add_enabled_ui(editable,|ui|{ui.horizontal_wrapped(|ui|{if ui.button("Set XY").clicked(){self.c.set_point(self.selected,p);}if ui.add_enabled(!matches!(self.selected,0|1|2|7),egui::Button::new("Set XY + color")).on_hover_text("For buy / buy_check use Set XY. Buy RGB maximum is a separate threshold.").clicked(){self.c.set_point(self.selected,p);self.c.set_color(self.selected,c);}});});}else{ui.label("Start Camera to select a pixel.");}}
}

const BG: Color32 = Color32::from_rgb(15, 19, 27);
const PANEL: Color32 = Color32::from_rgb(22, 28, 39);
const CARD: Color32 = Color32::from_rgb(29, 37, 50);
const BORDER: Color32 = Color32::from_rgb(50, 63, 81);
const TEXT: Color32 = Color32::from_rgb(225, 232, 242);
const MUTED: Color32 = Color32::from_rgb(155, 171, 190);
const ACCENT: Color32 = Color32::from_rgb(83, 173, 245);
const GREEN: Color32 = Color32::from_rgb(87, 218, 163);
const AMBER: Color32 = Color32::from_rgb(242, 191, 100);
const RED: Color32 = Color32::from_rgb(239, 115, 122);

fn apply_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut style = (*ctx.style()).clone();
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.extreme_bg_color = BG;
    v.faint_bg_color = PANEL;
    v.override_text_color = Some(TEXT);
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1., TEXT);
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1., TEXT);
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1., TEXT);
    v.widgets.active.fg_stroke = egui::Stroke::new(1., TEXT);
    v.widgets.open.fg_stroke = egui::Stroke::new(1., TEXT);
    v.widgets.open.bg_fill = CARD;
    v.widgets.open.weak_bg_fill = CARD;
    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1., BORDER);
    v.widgets.inactive.bg_fill = CARD;
    v.widgets.inactive.weak_bg_fill = CARD;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1., BORDER);
    v.widgets.hovered.bg_fill = Color32::from_rgb(43, 58, 77);
    v.widgets.hovered.weak_bg_fill = v.widgets.hovered.bg_fill;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1., ACCENT);
    v.widgets.active.bg_fill = Color32::from_rgb(43, 68, 93);
    v.widgets.active.weak_bg_fill = v.widgets.active.bg_fill;
    v.selection.bg_fill = Color32::from_rgb(36, 70, 101);
    v.selection.stroke = egui::Stroke::new(1., ACCENT);
    style.visuals = v;
    style.spacing.item_spacing = Vec2::new(7., 5.);
    style.spacing.button_padding = Vec2::new(8., 4.);
    style.spacing.interact_size.y = 24.;
    ctx.set_style_of(egui::Theme::Dark, style);
}
fn card() -> egui::Frame {
    egui::Frame::default().fill(PANEL).stroke(egui::Stroke::new(1., BORDER))
        .corner_radius(6.).inner_margin(8.)
}
fn metric(ui: &mut egui::Ui, label: &str, value: String, accent: Color32) {
    ui.label(RichText::new(label).size(11.).color(MUTED));
    ui.label(RichText::new(value).size(17.).strong().color(accent));
}
fn num<T:egui::emath::Numeric>(ui:&mut egui::Ui,label:&str,v:&mut T){
    ui.label(label); ui.add(egui::DragValue::new(v)); ui.end_row();
}
fn dot(ui:&mut egui::Ui, color:Color32){
    let (r,_) = ui.allocate_exact_size(Vec2::splat(10.),egui::Sense::hover());
    ui.painter().circle_filled(r.center(),4.,color);
}
fn color_chip(ui:&mut egui::Ui, value:u32){
    ui.horizontal(|ui|{
        let color=Color32::from_rgb((value>>16) as u8,(value>>8) as u8,value as u8);
        let (r,_) = ui.allocate_exact_size(Vec2::splat(15.),egui::Sense::hover());
        ui.painter().rect_filled(r,3.,color);
        ui.monospace(format!("#{value:06X}"));
    });
}
impl App {
    fn toolbar(&mut self, ui:&mut egui::Ui, st:&Stats, running:bool){
        ui.horizontal_wrapped(|ui|{
            ui.label(RichText::new("STICKER").size(23.).strong().color(TEXT));
            ui.label(RichText::new("PC / 5.7").size(15.).strong().color(ACCENT));
            ui.separator();
            dot(ui,if running {GREEN} else {MUTED});
            ui.label(RichText::new(if running {format!("{:?}",self.mode)} else {"Idle".into()}).strong());
            ui.label(RichText::new("Rust / D3D11").small().color(MUTED));
            if ui.button(if self.show_settings {"Hide settings"} else {"Settings"}).clicked(){self.show_settings=!self.show_settings;}
        });
        ui.add_space(3.);
        ui.add_enabled_ui(!running,|ui|{
            ui.horizontal_wrapped(|ui|{
                ui.label(RichText::new("WINDOW").small().color(MUTED));
                if ui.button("Find LDPlayer").clicked(){self.refresh_windows();self.picked=None;self.picture=None;self.texture=None;}
                let before=self.hwnd;
                egui::ComboBox::from_id_salt("window").width(205.)
                    .selected_text(self.windows.iter().find(|w|w.h==self.hwnd).map_or("Select LDPlayer",|w|w.label.as_str()))
                    .show_ui(ui,|ui|{for w in &self.windows{ui.selectable_value(&mut self.hwnd,w.h,&w.label);}});
                if before!=self.hwnd{self.child=0;self.refresh_children();self.picked=None;self.picture=None;self.texture=None;}
                ui.label(RichText::new("INPUT").small().color(MUTED));
                egui::ComboBox::from_id_salt("child").width(150.)
                    .selected_text(self.children.iter().find(|w|w.h==self.child).map_or("Auto",|w|w.label.as_str()))
                    .show_ui(ui,|ui|{for w in &self.children{ui.selectable_value(&mut self.child,w.h,&w.label);}});
            });
        });
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(!running,egui::Button::new("Camera / pipette")).clicked(){self.start(Mode::Camera);}
            if ui.add_enabled(!running,egui::Button::new("Preview / FPS")).clicked(){self.start(Mode::Preview);}
            if ui.add_enabled(!running,egui::Button::new("ROI debug")).on_hover_text("Inspect exact captured regions; no clicks").clicked(){self.start(Mode::Inspect);}
            if ui.add_enabled(!running&&self.allow,egui::Button::new("Live / color check")).clicked(){self.start(Mode::Live);}
            if ui.add_enabled(!running&&self.allow,egui::Button::new(RichText::new("TURBO ∞").strong().color(GREEN))).clicked(){self.start(Mode::Turbo);}
            if ui.add_enabled(running,egui::Button::new(RichText::new("STOP / Esc").strong().color(RED))).clicked(){self.stop();}
            ui.add_enabled(!running,egui::Checkbox::new(&mut self.allow,"Enable purchases")).on_hover_text("No price check. TURBO confirms blindly.");
        });
        ui.horizontal_wrapped(|ui|{
            ui.label(RichText::new(&st.status).strong().color(if running {ACCENT} else {TEXT}));
            if !self.notice.is_empty(){ui.label(RichText::new(&self.notice).color(AMBER));}
            if !st.phase.is_empty(){ui.label(RichText::new(&st.phase).color(MUTED));}
        });
    }
    fn settings(&mut self,ui:&mut egui::Ui,running:bool){
        ui.heading("Settings");
        ui.horizontal_wrapped(|ui|{
            for (tab,name) in [(SettingsTab::Picker,"Picker"),(SettingsTab::Coordinates,"XY"),(SettingsTab::Detection,"RGB"),(SettingsTab::Timing,"Timing")]{
                ui.selectable_value(&mut self.tab,tab,name);
            }
        });
        ui.separator();
        let editable=!running||self.mode==Mode::Camera;
        egui::ScrollArea::vertical().id_salt("settings_scroll").show(ui,|ui|{
            match self.tab {
                SettingsTab::Picker=>{
                    self.pixel_editor(ui);
                    ui.add_space(8.);
                    if ui.add_enabled(!running&&self.picked.is_some()&&self.picture.is_some(),egui::Button::new("Test selected safe control"))
                        .on_hover_text("Sends one real click. Select a harmless control in Camera, then STOP.").clicked(){self.test_click();}
                }
                SettingsTab::Coordinates=>{
                    ui.label(RichText::new("Click and check points").strong());
                    ui.label(RichText::new("Coordinates are relative to the LDPlayer client.").small().color(MUTED));
                    ui.add_enabled_ui(editable,|ui|{
                        egui::Grid::new("points").num_columns(3).striped(true).show(ui,|ui|{
                            ui.strong("Point");ui.strong("X");ui.strong("Y");ui.end_row();
                            for (i,k) in KEYS.iter().enumerate(){
                                let old=self.c.point(i);let mut p=old;ui.label(*k);
                                ui.add(egui::DragValue::new(&mut p[0]));ui.add(egui::DragValue::new(&mut p[1]));ui.end_row();
                                if p!=old{self.c.set_point(i,p);}
                            }
                        });
                    });
                }
                SettingsTab::Detection=>{
                    ui.label(RichText::new("Recognition and colors").strong());
                    ui.label(RichText::new("Buy check: sample the button background, not white lettering. Preview shows all contours, even when RGB rejects a row.").small().color(MUTED));
                    ui.add_enabled_ui(editable,|ui|{
                        ui.checkbox(&mut self.c.rgb_canny,"RGB Canny (experimental)").on_hover_text("Combines edge maps from B, G and R channels. Validate in ROI debug and Preview before use.");
                        egui::Grid::new("detect").num_columns(2).show(ui,|ui|{
                            num(ui,"Slots",&mut self.c.slot_count);num(ui,"Slot height",&mut self.c.slot_height);
                            num(ui,"Contour threshold >",&mut self.c.contours);num(ui,"Canny low",&mut self.c.canny_low);
                            num(ui,"Canny high",&mut self.c.canny_high);num(ui,"Minimum area",&mut self.c.min_contour_area);
                            num(ui,"Buy RGB maximum",&mut self.c.buy_color_max);
                            for (label,v) in [("Confirm",&mut self.c.confirm_color),("Cancel",&mut self.c.cancel_color),("OK",&mut self.c.ok_color),("Update checked",&mut self.c.update_color)]{
                                ui.label(label);ui.horizontal(|ui|{let mut on=v.is_some();if ui.checkbox(&mut on,"").changed(){*v=on.then_some(0)}if let Some(x)=v.as_mut(){ui.add(egui::DragValue::new(x));}});ui.end_row();
                            }
                        });
                    });
                    ui.label(RichText::new("Update checked = color of the selected checkbox, not the empty square.").small().color(MUTED));
                }
                SettingsTab::Timing=>{
                    ui.label(RichText::new("Timing / milliseconds").strong());
                    ui.add_enabled_ui(editable,|ui|{
                        egui::Grid::new("timing").num_columns(2).show(ui,|ui|{
                            num(ui,"Refresh interval",&mut self.c.refresh_ms);self.c.refresh_ms=self.c.refresh_ms.max(engine::MIN_REFRESH_MS);
                            num(ui,"Refresh gap",&mut self.c.refresh_gap_ms);num(ui,"Refresh settle",&mut self.c.refresh_settle_ms);
                            num(ui,"Confirm wait",&mut self.c.confirm_wait_ms);num(ui,"Confirm clicks",&mut self.c.confirm_clicks);
                            num(ui,"After confirm",&mut self.c.after_confirm_ms);num(ui,"Attempt limit (0 = ∞)",&mut self.c.max_attempts);
                        });
                    });
                    ui.label(RichText::new("Refresh minimum: 4000 ms. TURBO uses its own confirmation preset.").small().color(MUTED));
                }
            }
            ui.add_space(12.);ui.separator();
            ui.add_enabled_ui(editable,|ui|{
                ui.checkbox(&mut self.c.default_interval,"Default WGC interval").on_hover_text("Enable on older Windows versions if the custom interval is unsupported.");
                if ui.add_sized([ui.available_width(),32.],egui::Button::new(RichText::new("Save config.json").strong().color(ACCENT))).clicked(){self.save();}
            });
            if !editable{ui.label(RichText::new("Stop the session to edit settings.").small().color(MUTED));}
        });
    }
    fn dashboard(&mut self,ui:&mut egui::Ui,st:&Stats,running:bool){
        let cols=if ui.available_width()>=440. {4} else {2};
        let values=[("WGC FPS",if running {format!("{:.1}",self.rates.0)} else {"—".into()},ACCENT),
            ("Scan FPS",if running {format!("{:.1}",self.rates.1)} else {"—".into()},ACCENT),
            ("GPU copy + Map",format!("{:.2} ms",st.prep_ms),TEXT),
            ("Scan time",format!("{:.3} ms",st.scan_ms),TEXT),
            ("Frame age",format!("{:.2} ms",st.age_ms),TEXT),
            ("Dropped / sec",if running {format!("{:.1}",self.rates.2)} else {"—".into()},MUTED),
            ("Last attempt",format!("{:.2} ms",st.last_action_ms),TEXT),
            ("Attempts",st.attempts.to_string(),GREEN)];
        card().show(ui,|ui|{for (i,chunk) in values.chunks(cols).enumerate(){if i>0{ui.separator();}ui.columns(cols,|uis|{for (u,(name,val,col)) in uis.iter_mut().zip(chunk){metric(u,name,val.clone(),*col);}});}});
        ui.add_space(7.);
        card().show(ui,|ui|{
            ui.horizontal_wrapped(|ui|{
                ui.heading("Recognition");ui.label(RichText::new(format!("{} / {} rows",st.rows.len(),self.c.slot_count)).small().color(MUTED));
            });
            ui.label(RichText::new(format!("Buy RGB must be < #{:06X} · contour threshold > {}",self.c.buy_color_max,self.c.contours)).small().color(MUTED));
            ui.label(RichText::new(if self.c.rgb_canny {"Detector: RGB Canny (experimental)"}else{"Detector: grayscale Canny"}).small().color(MUTED));
            ui.label(RichText::new("Preview shows actual contours; Live/Turbo skips RGB-rejected regions.").small().color(MUTED));
            ui.separator();
            if st.rows.is_empty(){ui.label("Start Preview / FPS to inspect the current slots.");}
            else{
                // Keep rows compact and use available space rather than a fixed tiny table.
                egui::Grid::new("rows54").num_columns(4).min_col_width(((ui.available_width()-36.)/4.).max(36.)).striped(true).show(ui,|ui|{
                    for title in ["Slot","Contours","Check RGB","Result"]{ui.label(RichText::new(title).small().strong().color(MUTED));}ui.end_row();
                    for r in &st.rows{
                        let blocked=r.color>=self.c.buy_color_max;
                        let skipped=blocked&&matches!(self.mode,Mode::Live|Mode::Turbo);
                        ui.label(RichText::new(format!("{:02}",r.index+1)).strong());
                        ui.monospace(if skipped{"—".into()}else{r.count.to_string()});color_chip(ui,r.color);
                        let (label,col)=if blocked{("RGB blocked",AMBER)}else if r.hit{("Match",GREEN)}else{("No contours",MUTED)};
                        ui.label(RichText::new(label).color(col));ui.end_row();
                    }
                });
            }
        });
        ui.add_space(7.);
        card().show(ui,|ui|{
            egui::CollapsingHeader::new("Diagnostics").default_open(false).show(ui,|ui|{
                ui.horizontal_wrapped(|ui|{
                    ui.label(format!("Received {}",st.received));ui.separator();ui.label(format!("Analyzed {}",st.analyzed));ui.separator();ui.label(RichText::new(format!("Rejected {}",st.rejected)).color(if st.rejected>0{AMBER}else{MUTED}));ui.separator();ui.label(format!("Queued clicks {}",st.clicks));
                });
                egui::Grid::new("modal54").num_columns(3).striped(true).show(ui,|ui|{
                    for (label,color,matched) in [("Cancel",st.current_colors[0],Some(st.modal[0])),("OK",st.current_colors[1],Some(st.modal[1])),("Confirm",st.current_colors[2],None),("Update",st.current_colors[3],self.c.update_color.map(|v|v==st.current_colors[3]))]{
                        ui.label(label);color_chip(ui,color);ui.label(match matched {Some(true)=>"MATCH",Some(false)=>"no match",None=>"—"});ui.end_row();
                    }
                });
                if !st.last_click.is_empty(){ui.label(RichText::new(format!("Last click: {} (queued, not confirmed)",st.last_click)).small().color(MUTED));}
            });
        });
    }
    fn debug_view(&mut self,ui:&mut egui::Ui){
        ui.heading("ROI debug / exact capture");
        ui.label(RichText::new("Read-only mode. No clicks. These are the exact pixels and Canny settings used by the scanner.").color(MUTED));
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut self.debug_freeze,"Freeze snapshot");ui.label(RichText::new("Green = accepted contour · red = rejected contour").color(MUTED));});
        if !self.debug_freeze {
            let snapshot=self.session.as_ref().and_then(|s|s.debug.lock().unwrap().clone());
            if let Some(snapshot)=snapshot {
                if self.debug_snapshot.as_ref().is_none_or(|old|old.seq!=snapshot.seq) {
                    self.debug_textures.clear();
                    for (i,r) in snapshot.rows.iter().enumerate(){
                        let im=ColorImage::from_rgba_unmultiplied([r.width(),r.region.h as usize],&r.rgba);
                        self.debug_textures.push(ui.ctx().load_texture(format!("roi_debug_{i}"),im,TextureOptions::NEAREST));
                    }
                    self.debug_snapshot=Some(snapshot);
                }
            }
        }
        let Some(snapshot)=self.debug_snapshot.as_ref() else {ui.label("Waiting for first diagnostic frame...");return};
        ui.label(format!("Snapshot {} | {} rows | {} {}/{} | contours > {} | RGB < #{:06X}",snapshot.seq,snapshot.rows.len(),if snapshot.rgb_canny{"RGB Canny"}else{"Gray Canny"},snapshot.low,snapshot.high,snapshot.threshold,snapshot.color_max));
        if ui.button("Copy diagnostic report").clicked(){
            let mut report=format!("ROI snapshot {} | {} {}/{} | contours > {} | RGB < #{:06X}\n",snapshot.seq,if snapshot.rgb_canny{"RGB Canny"}else{"Gray Canny"},snapshot.low,snapshot.high,snapshot.threshold,snapshot.color_max);
            for (i,r) in snapshot.rows.iter().enumerate(){report.push_str(&format!("Slot {} ROI {},{} {}x{} RGB #{:06X} edges {} found {} kept {} rejected {} (nested/hole {}, area {})\n",i+1,r.region.x,r.region.y,r.region.w,r.region.h,r.rgb,r.edge_pixels,r.total,r.kept,r.total-r.kept,r.nested_or_hole,r.too_small));}
            ui.ctx().copy_text(report);
        }
        ui.add_space(5.);
        for (i,(r,tex)) in snapshot.rows.iter().zip(&self.debug_textures).enumerate(){
            card().show(ui,|ui|{
                ui.horizontal_wrapped(|ui|{
                    ui.label(RichText::new(format!("Slot {:02}",i+1)).strong());
                    ui.monospace(format!("ROI ({}, {}) · {} x {} px",r.region.x,r.region.y,r.region.w,r.region.h));
                    color_chip(ui,r.rgb);
                });
                let zoom=(ui.available_width()/r.width() as f32).min(96./r.region.h as f32).max(0.1);
                let panel_w=r.region.w as f32*zoom;
                ui.horizontal(|ui|{ui.spacing_mut().item_spacing.x=2.*zoom;for name in ["Original","Gray",if snapshot.rgb_canny{"RGB edges"}else{"Canny"},"Contours"]{
                    ui.add_sized([panel_w,18.],egui::Label::new(RichText::new(name).small().color(MUTED)));
                }});
                ui.add(egui::Image::new((tex.id(),Vec2::new(r.width() as f32*zoom,r.region.h as f32*zoom))));
                ui.horizontal_wrapped(|ui|{
                    ui.label(format!("Edges: {} px | Found: {}",r.edge_pixels,r.total));
                    ui.label(RichText::new(format!("Kept: {}",r.kept)).color(GREEN));
                    ui.label(RichText::new(format!("Rejected: {} (nested/hole {}, area {})",r.total-r.kept,r.nested_or_hole,r.too_small)).color(RED));
                    let label=if r.rgb>=snapshot.color_max{"RGB blocked"}else if r.kept>snapshot.threshold as usize{"Match"}else{"Below contour threshold"};
                    ui.label(RichText::new(label).color(if label=="Match"{GREEN}else{AMBER}));
                });
            });ui.add_space(4.);
        }
    }
    fn camera_view(&mut self,ui:&mut egui::Ui){
        ui.heading("Calibration preview");
        ui.label(RichText::new("Click to lock a pixel. Use the picker to save XY and RGB.").small().color(MUTED));
        ui.checkbox(&mut self.show_regions,"Show calibration overlay");
        if self.show_regions{ui.horizontal_wrapped(|ui|{ui.label(RichText::new("Green: sticker ROI").color(GREEN));ui.label(RichText::new("Blue: buy check").color(ACCENT));ui.label(RichText::new("Orange: buy click").color(AMBER));});}
        if let (Some(t),Some(im))=(&self.texture,&self.picture){
            let available=ui.available_size();let k=(available.x/im.w as f32).min((available.y-30.).max(1.)/im.h as f32).min(2.);
            let size=Vec2::new(im.w as f32*k,im.h as f32*k);let r=ui.add(egui::Image::new((t.id(),size)).sense(egui::Sense::click()));
            if let Some(pos)=r.hover_pos(){let q=pos-r.rect.min;let p=[((q.x/r.rect.width()*im.w as f32)as u32).min(im.w-1),((q.y/r.rect.height()*im.h as f32)as u32).min(im.h-1)];self.hover=Some(p);if r.clicked(){self.picked=Some(p);}}
            if self.show_regions {
                let painter=ui.painter().with_clip_rect(r.rect);
                let to_pos=|x:u32,y:u32|r.rect.min+Vec2::new(x as f32*r.rect.width()/im.w as f32,y as f32*r.rect.height()/im.h as f32);
                for i in 0..self.c.slot_count.min(50){
                    let d=i.saturating_mul(self.c.slot_height);
                    let a=self.c.top;let b=self.c.bottom;
                    if a[0]<b[0]&&a[1]<b[1]&&b[0]<=im.w&&b[1].saturating_add(d)<=im.h {
                        let rr=egui::Rect::from_min_max(to_pos(a[0],a[1]+d),to_pos(b[0],b[1]+d));
                        painter.rect_stroke(rr,0.,egui::Stroke::new(1.5,GREEN),egui::StrokeKind::Inside);
                        painter.text(rr.left_top(),egui::Align2::RIGHT_TOP,(i+1).to_string(),egui::FontId::monospace(10.),GREEN);
                    }
                    for (p,col) in [(self.c.point(7),ACCENT),(self.c.buy,AMBER)] {
                        let y=p[1].saturating_add(d);
                        if p[0]<im.w&&y<im.h{let q=to_pos(p[0],y);painter.circle_stroke(q,4.,egui::Stroke::new(1.5,col));}
                    }
                }
            }
            if let Some(p)=self.picked.or(self.hover){if p[0]<im.w&&p[1]<im.h{let center=r.rect.min+Vec2::new((p[0]as f32+0.5)*k,(p[1]as f32+0.5)*k);ui.painter().circle_stroke(center,5.,egui::Stroke::new(1.5,GREEN));}}
            ui.label(RichText::new(format!("Client {} × {}",im.w,im.h)).color(MUTED));
        }else{ui.label("Waiting for the first camera frame…");}
    }
}
impl eframe::App for App {
    fn update(&mut self,ctx:&egui::Context,_frame:&mut eframe::Frame){
        if ctx.input(|i|i.key_pressed(egui::Key::Escape)){self.stop();}
        let st=self.sync(ctx);let running=self.running();
        egui::TopBottomPanel::top("toolbar54").frame(egui::Frame::default().fill(PANEL).inner_margin(12.)).show(ctx,|ui|self.toolbar(ui,&st,running));
        egui::TopBottomPanel::bottom("footer54").frame(egui::Frame::default().fill(PANEL).inner_margin(8.)).show(ctx,|ui|{
            ui.horizontal_wrapped(|ui|{ui.label(RichText::new("V5.7 / RGB Canny").small().color(MUTED));ui.separator();ui.label(RichText::new("No price check · TURBO blind confirm · Esc to stop in active window").small().color(AMBER));});
        });
        if self.show_settings{egui::SidePanel::right("settings55").default_width(290.).min_width(235.).resizable(true).frame(egui::Frame::default().fill(PANEL).inner_margin(9.)).show(ctx,|ui|self.settings(ui,running));}
        egui::CentralPanel::default().frame(egui::Frame::default().fill(BG).inner_margin(12.)).show(ctx,|ui|{
            if self.mode==Mode::Camera&&(running||self.picture.is_some()){self.camera_view(ui);}else if self.mode==Mode::Inspect{egui::ScrollArea::vertical().show(ui,|ui|self.debug_view(ui));}else{egui::ScrollArea::vertical().show(ui,|ui|self.dashboard(ui,&st,running));}
        });
        if running{ctx.request_repaint_after(Duration::from_millis(if self.mode==Mode::Camera{65}else{250}));}
    }
}
impl Drop for App{fn drop(&mut self){self.stop();}}
