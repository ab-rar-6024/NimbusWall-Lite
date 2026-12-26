//! Lightweight experimental Nimbus Motion Pack (`.nwp`) selective-motion renderer.
//!
//! Renders a static background image once into a software Direct2D bitmap and draws only
//! tiny procedural accent regions (glow pulse, drifting embers, fog, light beam) at the
//! pack's configured FPS (typically 12 FPS). Uses zero GPU VideoDecode, zero D3D11 swap
//! chain, and zero external scripting/browser runtime.

use std::path::Path;
use std::time::Instant;

use nw_core::motion_pack::{load_motion_pack_dir, MotionEffectKind, MotionPackManifest};
use nw_win32::thumb::extract_image_bgra;
use nw_win32::{WinError, WinResult};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
    D2D1_BITMAP_PROPERTIES, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};

pub struct MotionPackPlayer {
    target_hwnd: HWND,
    pub manifest: MotionPackManifest,
    width: i32,
    height: i32,
    _factory: ID2D1Factory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    bg_bitmap: ID2D1Bitmap,
    mem_dc: HDC,
    mem_bmp: HBITMAP,
    old_bmp: HGDIOBJ,
    started_at: Instant,
    fps_window_start: Instant,
    fps_frame_count: u32,
    pub measured_fps: f32,
}

impl MotionPackPlayer {
    pub fn load(target_hwnd: HWND, pack_dir: &Path, width: i32, height: i32) -> WinResult<Self> {
        let (manifest, bg_path) = load_motion_pack_dir(pack_dir)
            .map_err(|e| WinError::new("load_motion_pack_dir", e.to_string()))?;
        let w = width.max(64);
        let h = height.max(64);
        let bg = extract_image_bgra(&bg_path, w, h)
            .ok_or_else(|| WinError::new("extract_image_bgra", "could not decode background"))?;

        // SAFETY: Standard single-threaded Direct2D software factory + DC render target.
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .map_err(|e| WinError::new("D2D1CreateFactory", e.to_string()))?;

        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let target = unsafe { factory.CreateDCRenderTarget(&rt_props) }
            .map_err(|e| WinError::new("CreateDCRenderTarget", e.to_string()))?;

        let brush = unsafe {
            target.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                None,
            )
        }
        .map_err(|e| WinError::new("CreateSolidColorBrush", e.to_string()))?;

        let bmp_props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let bg_bitmap = unsafe {
            target.CreateBitmap(
                windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                    width: bg.width,
                    height: bg.height,
                },
                Some(bg.bgra.as_ptr() as *const _),
                bg.width * 4,
                &bmp_props,
            )
        }
        .map_err(|e| WinError::new("CreateBitmap", e.to_string()))?;

        let screen_dc = unsafe { GetDC(target_hwnd) };
        let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
        let mem_bmp = unsafe { CreateCompatibleBitmap(screen_dc, w, h) };
        let old_bmp = unsafe { SelectObject(mem_dc, HGDIOBJ(mem_bmp.0)) };
        unsafe {
            let _ = ReleaseDC(target_hwnd, screen_dc);
        }

        let mut player = Self {
            target_hwnd,
            manifest,
            width: w,
            height: h,
            _factory: factory,
            target,
            brush,
            bg_bitmap,
            mem_dc,
            mem_bmp,
            old_bmp,
            started_at: Instant::now(),
            fps_window_start: Instant::now(),
            fps_frame_count: 0,
            measured_fps: 0.0,
        };
        player.render_frame();
        Ok(player)
    }

    pub fn interval_ms(&self) -> u32 {
        let fps = self.manifest.fps.clamp(4, 30);
        (1000 / fps).max(33)
    }

    pub fn render_frame(&mut self) {
        let t = self.started_at.elapsed().as_secs_f32();
        let w = self.width as f32;
        let h = self.height as f32;
        let bind_rc = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };

        // SAFETY: Bind software D2D target to our owned offscreen DIB, draw background + accents,
        // and BitBlt onto the wallpaper host HWND DC.
        unsafe {
            if self.target.BindDC(self.mem_dc, &bind_rc).is_err() {
                return;
            }
            self.target.BeginDraw();
            let dst = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w,
                bottom: h,
            };
            self.target.DrawBitmap(
                &self.bg_bitmap,
                Some(&dst),
                1.0,
                windows::Win32::Graphics::Direct2D::D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );

            for (ri, r) in self.manifest.regions.iter().enumerate() {
                let (cr, cg, cb) = parse_hex_rgb(&r.color_hex);
                let rx = r.x * w;
                let ry = r.y * h;
                let rw = (r.width * w).max(8.0);
                let rh = (r.height * h).max(8.0);
                let spd = r.speed.max(0.1);
                let base_a = r.intensity.clamp(0.05, 1.0);

                match r.kind {
                    MotionEffectKind::GlowPulse => {
                        let pulse = 0.55 + 0.45 * (t * spd * 1.6 + ri as f32).sin();
                        let cx = rx + rw * 0.5;
                        let cy = ry + rh * 0.5;
                        for layer in 0..3 {
                            let scale = 1.0 + layer as f32 * 0.55;
                            let alpha = base_a * pulse * (0.28 / (layer as f32 + 1.0));
                            self.brush.SetColor(&D2D1_COLOR_F {
                                r: cr,
                                g: cg,
                                b: cb,
                                a: alpha,
                            });
                            let ell = D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: cx, y: cy },
                                radiusX: rw * 0.5 * scale,
                                radiusY: rh * 0.5 * scale,
                            };
                            self.target.FillEllipse(&ell, &self.brush);
                        }
                    }
                    MotionEffectKind::Particles => {
                        let count = r.count.clamp(1, 32);
                        for i in 0..count {
                            let seed = (i as f32 * 0.754_877_7 + ri as f32 * 3.17).fract();
                            let phase = ((t * spd * 0.08 + seed) % 1.0 + 1.0) % 1.0;
                            let px = rx
                                + ((seed * 7.31 + (t * 0.25 + i as f32).sin() * 0.04) % 1.0).abs()
                                    * rw;
                            let py = ry + (1.0 - phase) * rh;
                            let rad = 1.6 + ((i % 3) as f32) * 1.0;
                            let fade = (phase * std::f32::consts::PI).sin().max(0.0);
                            self.brush.SetColor(&D2D1_COLOR_F {
                                r: cr,
                                g: cg,
                                b: cb,
                                a: base_a * fade * 0.85,
                            });
                            self.target.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: D2D_POINT_2F { x: px, y: py },
                                    radiusX: rad,
                                    radiusY: rad,
                                },
                                &self.brush,
                            );
                        }
                    }
                    MotionEffectKind::FogDrift => {
                        let drift = (t * spd * 0.18 + ri as f32).sin() * rw * 0.14;
                        let ell = D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: rx + rw * 0.5 + drift,
                                y: ry + rh * 0.5,
                            },
                            radiusX: rw * 0.52,
                            radiusY: rh * 0.45,
                        };
                        self.brush.SetColor(&D2D1_COLOR_F {
                            r: cr,
                            g: cg,
                            b: cb,
                            a: base_a * 0.22,
                        });
                        self.target.FillEllipse(&ell, &self.brush);
                    }
                    MotionEffectKind::LightBeam => {
                        let sweep =
                            ((t * spd * 0.12 + ri as f32 * 0.3) % 1.0) * (rw * 1.4) - rw * 0.2;
                        let ell = D2D1_ELLIPSE {
                            point: D2D_POINT_2F {
                                x: rx + sweep,
                                y: ry + rh * 0.5,
                            },
                            radiusX: (rw * 0.14).max(16.0),
                            radiusY: rh * 0.55,
                        };
                        self.brush.SetColor(&D2D1_COLOR_F {
                            r: cr,
                            g: cg,
                            b: cb,
                            a: base_a * 0.18,
                        });
                        self.target.FillEllipse(&ell, &self.brush);
                    }
                }
            }

            if self.target.EndDraw(None, None).is_ok() {
                let hdc = GetDC(self.target_hwnd);
                if !hdc.0.is_null() {
                    let _ = BitBlt(
                        hdc,
                        0,
                        0,
                        self.width,
                        self.height,
                        self.mem_dc,
                        0,
                        0,
                        SRCCOPY,
                    );
                    let _ = ReleaseDC(self.target_hwnd, hdc);
                }
            }
        }

        self.fps_frame_count += 1;
        let elapsed = self.fps_window_start.elapsed().as_secs_f32();
        if elapsed >= 1.0 {
            self.measured_fps = self.fps_frame_count as f32 / elapsed;
            self.fps_frame_count = 0;
            self.fps_window_start = Instant::now();
        }
    }
}

impl Drop for MotionPackPlayer {
    fn drop(&mut self) {
        // SAFETY: Releases GDI offscreen bitmap/DC owned exclusively by this player.
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old_bmp);
            let _ = DeleteObject(HGDIOBJ(self.mem_bmp.0));
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

fn parse_hex_rgb(hex: &str) -> (f32, f32, f32) {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 {
        return (0.22, 0.79, 0.35);
    }
    let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(0x39) as f32 / 255.0;
    let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(0xC9) as f32 / 255.0;
    let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(0x5A) as f32 / 255.0;
    (r, g, b)
}
