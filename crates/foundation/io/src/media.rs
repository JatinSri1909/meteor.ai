//! Review media exporters kept independent of render internals:
//! labeled paginated frame sheets, streaming animated GIFs, and FFmpeg H.264 MP4 piping.

use font8x8::{UnicodeFonts, BASIC_FONTS};
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, RgbaImage};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const MAX_SHEET_DIM: u32 = 4096;
const MAX_FFMPEG_STDERR: usize = 8192;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaCapabilities {
    pub frames: bool,
    pub sheet: bool,
    pub gif: bool,
    pub mp4: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ffmpeg_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mp4_unavailable_reason: Option<String>,
}

fn configured_ffmpeg_path() -> String {
    std::env::var("METEOR_FFMPEG_PATH")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "ffmpeg".to_string())
}

/// Detects FFmpeg and `libx264` availability before rendering starts.
pub fn probe_media_capabilities() -> MediaCapabilities {
    let bin = configured_ffmpeg_path();
    let check = Command::new(&bin)
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();
    match check {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if stdout.contains("libx264") {
                MediaCapabilities {
                    frames: true,
                    sheet: true,
                    gif: true,
                    mp4: true,
                    ffmpeg_path: Some(bin),
                    mp4_unavailable_reason: None,
                }
            } else {
                MediaCapabilities {
                    frames: true,
                    sheet: true,
                    gif: true,
                    mp4: false,
                    ffmpeg_path: Some(bin),
                    mp4_unavailable_reason: Some(
                        "FFmpeg was found, but the libx264 encoder is unavailable.".into(),
                    ),
                }
            }
        }
        Ok(out) => MediaCapabilities {
            frames: true,
            sheet: true,
            gif: true,
            mp4: false,
            ffmpeg_path: None,
            mp4_unavailable_reason: Some(format!(
                "FFmpeg exited with status {} while probing encoders.",
                out.status
            )),
        },
        Err(err) => MediaCapabilities {
            frames: true,
            sheet: true,
            gif: true,
            mp4: false,
            ffmpeg_path: None,
            mp4_unavailable_reason: Some(format!(
                "FFmpeg executable '{bin}' not found ({err}). Install FFmpeg or set METEOR_FFMPEG_PATH; frames, sheet, and GIF remain available."
            )),
        },
    }
}

/// Streaming paginated contact-sheet compositor with labeled aspect-preserving thumbnails.
pub struct FrameSheetWriter {
    output_dir: PathBuf,
    columns: u32,
    tile_w: u32,
    tile_h: u32,
    label_h: u32,
    max_rows_per_page: u32,
    page_tiles: Vec<(Vec<u8>, String)>,
    page_index: usize,
    written_files: Vec<String>,
}

impl FrameSheetWriter {
    pub fn new(
        output_dir: PathBuf,
        src_width: u32,
        src_height: u32,
        columns: u32,
        tile_size: u32,
    ) -> Self {
        let columns = columns.clamp(1, 16);
        let tile_max = tile_size.clamp(64, 1024);
        let aspect = src_width.max(1) as f32 / src_height.max(1) as f32;
        let (tile_w, tile_h) = if aspect >= 1.0 {
            (
                tile_max,
                ((tile_max as f32 / aspect).round() as u32).max(32),
            )
        } else {
            (
                ((tile_max as f32 * aspect).round() as u32).max(32),
                tile_max,
            )
        };
        let label_h = 16u32;
        let cell_w = tile_w + 4;
        let cell_h = tile_h + label_h + 4;
        let eff_cols = columns.min((MAX_SHEET_DIM / cell_w.max(1)).max(1));
        let max_rows = (MAX_SHEET_DIM / cell_h.max(1)).max(1);
        Self {
            output_dir,
            columns: eff_cols,
            tile_w,
            tile_h,
            label_h,
            max_rows_per_page: max_rows,
            page_tiles: Vec::new(),
            page_index: 0,
            written_files: Vec::new(),
        }
    }

    pub fn push_frame(
        &mut self,
        src_w: u32,
        src_h: u32,
        rgba: &[u8],
        label: String,
    ) -> Result<(), String> {
        let thumb = downsample_rgba(src_w, src_h, rgba, self.tile_w, self.tile_h);
        self.page_tiles.push((thumb, label));
        let cap = (self.columns * self.max_rows_per_page) as usize;
        if self.page_tiles.len() >= cap {
            self.flush_page()?;
        }
        Ok(())
    }

    fn flush_page(&mut self) -> Result<(), String> {
        if self.page_tiles.is_empty() {
            return Ok(());
        }
        let count = self.page_tiles.len() as u32;
        let cols = count.min(self.columns);
        let rows = count.div_ceil(self.columns);
        let pad = 4u32;
        let cell_w = self.tile_w + pad;
        let cell_h = self.tile_h + self.label_h + pad;
        let page_w = cols * cell_w + pad;
        let page_h = rows * cell_h + pad;

        let mut buf = vec![24u8; (page_w as usize) * (page_h as usize) * 4];
        for px in buf.as_chunks_mut::<4>().0 {
            px[0] = 20;
            px[1] = 22;
            px[2] = 26;
            px[3] = 255;
        }

        for (i, (thumb, label)) in self.page_tiles.iter().enumerate() {
            let col = (i as u32) % self.columns;
            let row = (i as u32) / self.columns;
            let ox = pad + col * cell_w;
            let oy = pad + row * cell_h;

            // Draw label background strip
            for y in oy..(oy + self.label_h).min(page_h) {
                for x in ox..(ox + self.tile_w).min(page_w) {
                    let dst = ((y * page_w + x) * 4) as usize;
                    buf[dst] = 32;
                    buf[dst + 1] = 35;
                    buf[dst + 2] = 42;
                    buf[dst + 3] = 255;
                }
            }
            draw_bitmap_label(&mut buf, page_w, page_h, ox + 4, oy + 4, label);

            // Blit thumbnail
            let img_y0 = oy + self.label_h;
            for ty in 0..self.tile_h {
                let dst_y = img_y0 + ty;
                if dst_y >= page_h {
                    break;
                }
                let src_row = (ty * self.tile_w * 4) as usize;
                let dst_row = ((dst_y * page_w + ox) * 4) as usize;
                let row_bytes = (self.tile_w * 4) as usize;
                buf[dst_row..dst_row + row_bytes]
                    .copy_from_slice(&thumb[src_row..src_row + row_bytes]);
            }
        }

        let png = assets::png::encode_rgba_png(page_w, page_h, &buf);
        self.page_index += 1;
        let name = if self.page_index == 1
            && self.page_tiles.len() < (self.columns * self.max_rows_per_page) as usize
        {
            "sheet.png".to_string()
        } else {
            format!("sheet_{:04}.png", self.page_index)
        };
        let target = self.output_dir.join(&name);
        write_atomic_bytes(&target, &png)?;
        self.written_files.push(name);
        self.page_tiles.clear();
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<String>, String> {
        self.flush_page()?;
        Ok(self.written_files)
    }
}

fn downsample_rgba(src_w: u32, src_h: u32, src: &[u8], dst_w: u32, dst_h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    for dy in 0..dst_h {
        let sy = ((dy as f32 + 0.5) * src_h as f32 / dst_h as f32)
            .floor()
            .clamp(0.0, (src_h.saturating_sub(1)) as f32) as u32;
        for dx in 0..dst_w {
            let sx = ((dx as f32 + 0.5) * src_w as f32 / dst_w as f32)
                .floor()
                .clamp(0.0, (src_w.saturating_sub(1)) as f32) as u32;
            let si = ((sy * src_w + sx) * 4) as usize;
            let di = ((dy * dst_w + dx) * 4) as usize;
            if si + 4 <= src.len() {
                out[di..di + 4].copy_from_slice(&src[si..si + 4]);
            }
        }
    }
    out
}

fn draw_bitmap_label(buf: &mut [u8], w: u32, h: u32, ox: u32, oy: u32, text: &str) {
    let mut cx = ox;
    for ch in text.chars() {
        if cx + 8 > w {
            break;
        }
        if let Some(glyph) = BASIC_FONTS.get(ch) {
            for (row, byte) in glyph.iter().enumerate() {
                let py = oy + row as u32;
                if py >= h {
                    break;
                }
                for col in 0..8u32 {
                    if (byte >> col) & 1 != 0 {
                        let px = cx + col;
                        if px < w {
                            let idx = ((py * w + px) * 4) as usize;
                            buf[idx] = 235;
                            buf[idx + 1] = 240;
                            buf[idx + 2] = 248;
                            buf[idx + 3] = 255;
                        }
                    }
                }
            }
        }
        cx += 8;
    }
}

/// Streaming animated GIF writer with cumulative centisecond frame timing.
pub struct GifStreamWriter {
    final_path: PathBuf,
    tmp_path: PathBuf,
    encoder: Option<GifEncoder<BufWriter<File>>>,
    fps: f64,
    frame_index: usize,
    cumulative_cs: u64,
}

impl GifStreamWriter {
    pub fn new(output_path: PathBuf, fps: f32) -> Result<Self, String> {
        if !fps.is_finite() || fps <= 0.0 || fps > 100.0 {
            return Err(format!(
                "GIF output supports output_fps in (0, 100] (1 centisecond minimum frame delay); got {fps}"
            ));
        }
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let tmp_path = temp_sibling(&output_path);
        let file = File::create(&tmp_path).map_err(|e| format!("Create GIF: {e}"))?;
        let mut encoder = GifEncoder::new_with_speed(BufWriter::new(file), 10);
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(|e| format!("GIF repeat: {e}"))?;
        Ok(Self {
            final_path: output_path,
            tmp_path,
            encoder: Some(encoder),
            fps: f64::from(fps.max(0.1)),
            frame_index: 0,
            cumulative_cs: 0,
        })
    }

    pub fn push_rgba_frame(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        let Some(enc) = self.encoder.as_mut() else {
            return Err("GIF writer already closed".into());
        };
        let next_cs = (((self.frame_index + 1) as f64) * 100.0 / self.fps).round() as u64;
        let delay_cs = next_cs.saturating_sub(self.cumulative_cs).max(1);
        self.cumulative_cs += delay_cs;
        self.frame_index += 1;

        let img = RgbaImage::from_raw(width, height, rgba.to_vec())
            .ok_or("Invalid RGBA dimensions for GIF frame")?;
        let delay = Delay::from_numer_denom_ms((delay_cs as u32) * 10, 1);
        let frame = Frame::from_parts(img, 0, 0, delay);
        enc.encode_frame(frame)
            .map_err(|e| format!("GIF encode frame: {e}"))
    }

    pub fn cancel(mut self) {
        self.encoder = None;
        let _ = std::fs::remove_file(&self.tmp_path);
    }

    pub fn finish(mut self) -> Result<PathBuf, String> {
        // Drop encoder to flush trailer bytes before atomic rename
        self.encoder = None;
        std::fs::rename(&self.tmp_path, &self.final_path).map_err(|e| {
            let _ = std::fs::remove_file(&self.tmp_path);
            format!("Finalize GIF: {e}")
        })?;
        Ok(self.final_path)
    }
}

/// Streaming H.264 YUV420p MP4 writer piping RGB24 frames directly to FFmpeg.
pub struct Mp4StreamWriter {
    final_path: PathBuf,
    tmp_path: PathBuf,
    child: Option<Child>,
    src_w: u32,
    src_h: u32,
    enc_w: u32,
    enc_h: u32,
    rgb_scratch: Vec<u8>,
}

impl Mp4StreamWriter {
    pub fn new(output_path: PathBuf, width: u32, height: u32, fps: f32) -> Result<Self, String> {
        let caps = probe_media_capabilities();
        if !caps.mp4 {
            return Err(caps
                .mp4_unavailable_reason
                .unwrap_or_else(|| "FFmpeg with libx264 is unavailable".into()));
        }
        let bin = caps.ffmpeg_path.unwrap_or_else(configured_ffmpeg_path);
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let tmp_path = temp_sibling(&output_path);
        let enc_w = width + (width & 1);
        let enc_h = height + (height & 1);
        let size_arg = format!("{enc_w}x{enc_h}");
        let fps_arg = format!("{:.4}", fps.max(0.1));

        let child = Command::new(&bin)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "-s",
                &size_arg,
                "-r",
                &fps_arg,
                "-i",
                "-",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
            ])
            .arg(&tmp_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to launch FFmpeg: {e}"))?;

        Ok(Self {
            final_path: output_path,
            tmp_path,
            child: Some(child),
            src_w: width,
            src_h: height,
            enc_w,
            enc_h,
            rgb_scratch: vec![0u8; (enc_w as usize) * (enc_h as usize) * 3],
        })
    }

    pub fn display_crop(&self) -> Option<[u32; 2]> {
        if self.enc_w != self.src_w || self.enc_h != self.src_h {
            Some([self.src_w, self.src_h])
        } else {
            None
        }
    }

    pub fn push_rgba_frame(&mut self, rgba: &[u8]) -> Result<(), String> {
        let Some(child) = self.child.as_mut() else {
            return Err("MP4 writer already closed".into());
        };
        let Some(stdin) = child.stdin.as_mut() else {
            return Err("FFmpeg stdin unavailable".into());
        };
        for y in 0..self.enc_h {
            let sy = y.min(self.src_h - 1);
            for x in 0..self.enc_w {
                let sx = x.min(self.src_w - 1);
                let si = ((sy * self.src_w + sx) * 4) as usize;
                let di = ((y * self.enc_w + x) * 3) as usize;
                self.rgb_scratch[di] = rgba[si];
                self.rgb_scratch[di + 1] = rgba[si + 1];
                self.rgb_scratch[di + 2] = rgba[si + 2];
            }
        }
        stdin
            .write_all(&self.rgb_scratch)
            .map_err(|e| format!("FFmpeg pipe write failed: {e}"))
    }

    pub fn cancel(mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.stdin.take();
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_file(&self.tmp_path);
    }

    pub fn finish(mut self) -> Result<PathBuf, String> {
        let Some(mut child) = self.child.take() else {
            return Err("MP4 writer already closed".into());
        };
        drop(child.stdin.take());
        let mut err_buf = Vec::new();
        if let Some(mut stderr) = child.stderr.take() {
            let _ = stderr
                .by_ref()
                .take(MAX_FFMPEG_STDERR as u64)
                .read_to_end(&mut err_buf);
        }
        let status = child
            .wait()
            .map_err(|e| format!("FFmpeg wait failed: {e}"))?;
        if !status.success() {
            let _ = std::fs::remove_file(&self.tmp_path);
            let msg = String::from_utf8_lossy(&err_buf);
            return Err(format!("FFmpeg exited with {status}: {}", msg.trim()));
        }
        std::fs::rename(&self.tmp_path, &self.final_path).map_err(|e| {
            let _ = std::fs::remove_file(&self.tmp_path);
            format!("Finalize MP4: {e}")
        })?;
        Ok(self.final_path)
    }
}

static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn temp_sibling(path: &Path) -> PathBuf {
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("output");
    path.with_file_name(format!(".{name}.tmp.{}.{seq}", std::process::id()))
}

fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let tmp = temp_sibling(path);
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.to_string());
    }
    Ok(())
}
