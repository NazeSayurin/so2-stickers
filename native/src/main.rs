//! Window-only WGC readback. Pack the configured rectangles on the GPU, map once,
//! write only requested BGRA pixels to a private stdout pipe. No input injection.
use serde::Deserialize;
use std::{error::Error, ffi::c_void, io::{self, Write}, time::Instant};
use windows::Win32::{Graphics::{Direct3D11::*, Dxgi::Common::DXGI_SAMPLE_DESC}, UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2}};
use windows_capture::{capture::{Context, GraphicsCaptureApiHandler}, frame::Frame, graphics_capture_api::InternalCaptureControl, settings::{ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings}, window::Window};

type Failure = Box<dyn Error + Send + Sync>;
type Res<T> = Result<T, Failure>;

#[derive(Clone, Copy, Deserialize)]
struct Region { x: u32, y: u32, w: u32, h: u32 }
#[derive(Clone, Copy, Deserialize)]
struct Geometry { frame_w: u32, frame_h: u32, dx: u32, dy: u32, w: u32, h: u32 }
#[derive(Deserialize)]
struct Spec { hwnd: usize, geometry: Vec<Geometry>, regions: Vec<Region> }

struct Capture {
    spec: Spec,
    staging: ID3D11Texture2D,
    payload: Vec<u8>,
    last_ts: i64,
}
impl GraphicsCaptureApiHandler for Capture {
    type Flags = Spec;
    type Error = Failure;
    fn new(ctx: Context<Spec>) -> Res<Self> {
        let spec = ctx.flags;
        let aw = spec.regions.iter().map(|r| r.w).max().ok_or("empty regions")?;
        let ah = spec.regions.iter().try_fold(0u32, |a,r| a.checked_add(r.h)).ok_or("atlas overflow")?;
        if aw == 0 || ah == 0 || aw > 16384 || ah > 16384 || aw as u64 * ah as u64 > 4_194_304 { return Err("invalid atlas dimensions".into()); }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: aw, Height: ah, MipLevels: 1, ArraySize: 1,
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0,
        };
        let mut staging = None;
        unsafe { ctx.device.CreateTexture2D(&desc, None, Some(&mut staging))?; }
        let bytes = spec.regions.iter().map(|r| r.w as usize * r.h as usize * 4).sum();
        Ok(Self { spec, staging: staging.ok_or("CreateTexture2D returned no texture")?, payload: vec![0; bytes], last_ts: -1 })
    }
    fn on_frame_arrived(&mut self, frame: &mut Frame<'_>, _control: InternalCaptureControl) -> Res<()> {
        let start = Instant::now();
        let ts = frame.timestamp()?.Duration;
        if ts <= self.last_ts { return Ok(()); }
        let geom = match self.spec.geometry.iter().find(|g| g.frame_w == frame.width() && g.frame_h == frame.height()) {
            Some(g) => *g,
            None => return Ok(()), // old / resized frame; Python stops if no valid fresh frame
        };
        let context = frame.device_context();
        let mut atlas_y = 0;
        for r in &self.spec.regions {
            let b = D3D11_BOX { left: geom.dx+r.x, top: geom.dy+r.y, front: 0, right: geom.dx+r.x+r.w, bottom: geom.dy+r.y+r.h, back: 1 };
            unsafe { context.CopySubresourceRegion(&self.staging, 0, 0, atlas_y, 0, frame.as_raw_texture(), 0, Some(&b)); }
            atlas_y += r.h;
        }
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?; }
        // Map succeeded; always Unmap before writing or returning.
        let mut offset = 0usize;
        let mut row = 0usize;
        for r in &self.spec.regions {
            let n = r.w as usize * 4;
            for _ in 0..r.h {
                let source = unsafe { std::slice::from_raw_parts((map.pData as *const u8).add(row * map.RowPitch as usize), n) };
                self.payload[offset..offset+n].copy_from_slice(source);
                offset += n; row += 1;
            }
        }
        unsafe { context.Unmap(&self.staging, 0); }
        self.last_ts = ts;
        let micros = start.elapsed().as_micros().min(u32::MAX as u128) as u32;
        // SPC4 | client w:u32 | client h:u32 | QPC time in 100ns:i64 | prep us:u32 | payload bytes:u32
        let mut header = [0u8;28];
        header[0..4].copy_from_slice(b"SPC4");
        header[4..8].copy_from_slice(&geom.w.to_le_bytes());
        header[8..12].copy_from_slice(&geom.h.to_le_bytes());
        header[12..20].copy_from_slice(&ts.to_le_bytes());
        header[20..24].copy_from_slice(&micros.to_le_bytes());
        header[24..28].copy_from_slice(&(self.payload.len() as u32).to_le_bytes());
        let stdout = io::stdout();
        let mut output = stdout.lock();
        output.write_all(&header)?;
        output.write_all(&self.payload)?;
        output.flush()?;
        Ok(())
    }
}
fn validate(spec: &Spec) -> Res<()> {
    if spec.hwnd == 0 || spec.geometry.is_empty() || spec.regions.is_empty() || spec.regions.len() > 256 { return Err("invalid window or region list".into()); }
    for g in &spec.geometry {
        if g.w == 0 || g.h == 0 || g.dx.checked_add(g.w).is_none_or(|v| v > g.frame_w) || g.dy.checked_add(g.h).is_none_or(|v| v > g.frame_h) { return Err("invalid client geometry".into()); }
        for r in &spec.regions {
            if r.w == 0 || r.h == 0 || r.x.checked_add(r.w).is_none_or(|v| v > g.w) || r.y.checked_add(r.h).is_none_or(|v| v > g.h) { return Err("region outside client".into()); }
        }
    }
    Ok(())
}
fn run() -> Res<()> {
    // Ignore failure if DPI mode was already set by the host.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let path = std::env::args_os().nth(1).ok_or("usage: sticker-native-capture.exe request.json [--default-interval]")?;
    let spec: Spec = serde_json::from_reader(std::fs::File::open(path)?)?;
    validate(&spec)?;
    let item = Window::from_raw_hwnd(spec.hwnd as *mut c_void);
    let interval = if std::env::args_os().any(|x| x == "--default-interval") { MinimumUpdateIntervalSettings::Default } else { MinimumUpdateIntervalSettings::Custom(std::time::Duration::ZERO) };
    let settings = Settings::new(item, CursorCaptureSettings::WithoutCursor, DrawBorderSettings::Default, SecondaryWindowSettings::Default, interval, DirtyRegionSettings::Default, ColorFormat::Bgra8, spec);
    Capture::start(settings).map_err(|e| format!("WGC: {e:?}").into())
}
fn main() {
    if let Err(e) = run() { eprintln!("{e}"); std::process::exit(1); }
}
