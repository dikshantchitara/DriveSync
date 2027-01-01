use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

/// Puts rclone.exe inside a release build, so DriveSync.exe is the only file needed.
/// Test and debug builds stay small and use the one beside the repo.
fn pack_rclone(out_dir: &std::path::Path) {
    let source = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../rclone.exe");
    println!("cargo:rerun-if-changed={}", source.display());
    let packed = out_dir.join("rclone.exe.gz");
    let mut out = File::create(&packed).unwrap();
    if env::var("PROFILE").as_deref() != Ok("release") {
        return;
    }
    match File::open(&source) {
        Ok(mut exe) => {
            let mut gz = flate2::write::GzEncoder::new(out, flate2::Compression::best());
            std::io::copy(&mut exe, &mut gz).unwrap();
            gz.finish().unwrap();
        }
        Err(_) => {
            let _ = out.flush();
            println!("cargo:warning=rclone.exe is not beside the repo: this build downloads it at first start");
        }
    }
}

/// Generates a multi-resolution Windows `.ico` from the DriveSync geometric logo
/// and compiles it via `windres` (GNU toolchain) so DriveSync.exe has a crisp
/// Explorer/taskbar icon out of the box.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    pack_rclone(&out_dir);
    let ico_path = out_dir.join("drivesync.ico");
    let rc_path = out_dir.join("drivesync.rc");
    let res_obj = out_dir.join("drivesync_res.o");

    if let Err(e) = write_ico(&ico_path) {
        println!("cargo:warning=Could not generate icon: {e}");
        return;
    }

    let version = env!("CARGO_PKG_VERSION");
    let commas = format!("{},0", version.replace('.', ","));
    let rc_content = format!(
        "1 ICON \"drivesync.ico\"\n\
         1 VERSIONINFO\n\
         FILEVERSION {commas}\n\
         PRODUCTVERSION {commas}\n\
         BEGIN\n\
           BLOCK \"StringFileInfo\"\n\
           BEGIN\n\
             BLOCK \"040904B0\"\n\
             BEGIN\n\
               VALUE \"CompanyName\", \"~DC27 (Dikshant Chitara)\"\n\
               VALUE \"FileDescription\", \"DriveSync - One-Way Google Drive Backup (Rust)\"\n\
               VALUE \"LegalCopyright\", \"Copyright (c) 2026 DC27 (Dikshant Chitara). Free to use. Not to be copied, changed or sold.\"\n\
               VALUE \"FileVersion\", \"{version}.0\"\n\
               VALUE \"InternalName\", \"DriveSync\"\n\
               VALUE \"OriginalFilename\", \"DriveSync.exe\"\n\
               VALUE \"ProductName\", \"DriveSync\"\n\
               VALUE \"ProductVersion\", \"{version}.0\"\n\
             END\n\
           END\n\
           BLOCK \"VarFileInfo\"\n\
           BEGIN\n\
             VALUE \"Translation\", 0x0409, 1200\n\
           END\n\
         END\n"
    );
    if fs::write(&rc_path, rc_content).is_err() {
        return;
    }

    // Try windres from PATH or rust-mingw sibling directory
    let windres_candidates = find_windres();
    for wr in windres_candidates {
        let status = Command::new(&wr)
            .current_dir(&out_dir)
            .arg("drivesync.rc")
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&res_obj)
            .status();
        if let Ok(s) = status {
            if s.success() {
                println!("cargo:rustc-link-arg={}", res_obj.display());
                return;
            }
        }
    }
    println!("cargo:warning=windres not found; EXE icon resource skipped (runtime window/tray icon still active)");
}

fn find_windres() -> Vec<String> {
    let mut out = vec!["windres.exe".to_string(), "x86_64-w64-mingw32-windres.exe".to_string()];
    if let Ok(rustc) = env::var("RUSTC") {
        let p = PathBuf::from(rustc);
        if let Some(bin) = p.parent() {
            // Look in toolchain's lib/rustlib/x86_64-pc-windows-gnu/bin/
            if let Some(root) = bin.parent() {
                let candidate = root
                    .join("lib")
                    .join("rustlib")
                    .join("x86_64-pc-windows-gnu")
                    .join("bin")
                    .join("windres.exe");
                if candidate.exists() {
                    out.insert(0, candidate.to_string_lossy().into_owned());
                }
            }
        }
    }
    out
}

fn write_ico(path: &PathBuf) -> std::io::Result<()> {
    let sizes = [256u32, 64, 32, 16];
    let mut images: Vec<(u32, Vec<u8>)> = Vec::new();
    for &sz in &sizes {
        images.push((sz, render_bmp_dib(sz)));
    }

    let mut f = File::create(path)?;
    // ICONDIR header: reserved=0, type=1 (icon), count
    f.write_all(&0u16.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&(images.len() as u16).to_le_bytes())?;

    let mut offset = 6 + 16 * images.len() as u32;
    for (sz, data) in &images {
        let wh = if *sz >= 256 { 0u8 } else { *sz as u8 };
        f.write_all(&[wh, wh, 0, 0])?;
        f.write_all(&1u16.to_le_bytes())?; // planes
        f.write_all(&32u16.to_le_bytes())?; // bpp
        f.write_all(&(data.len() as u32).to_le_bytes())?;
        f.write_all(&offset.to_le_bytes())?;
        offset += data.len() as u32;
    }

    for (_, data) in &images {
        f.write_all(data)?;
    }
    Ok(())
}

/// Renders an uncompressed 32-bit BGRA DIB (suitable for ICO without needing a PNG encoder in build.rs)
fn render_bmp_dib(size: u32) -> Vec<u8> {
    let w = size as usize;
    let h = size as usize;
    let and_row_bytes = ((w + 31) / 32) * 4;
    let mut out = Vec::with_capacity(40 + w * h * 4 + and_row_bytes * h);

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&((h * 2) as i32).to_le_bytes()); // height * 2 for XOR + AND masks
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bitcount
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&((w * h * 4) as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up BGRA pixels
    for y_inv in 0..h {
        let y = (h - 1 - y_inv) as f32 / (h as f32 - 1.0).max(1.0);
        for x_i in 0..w {
            let x = x_i as f32 / (w as f32 - 1.0).max(1.0);
            let [r, g, b, a] = sample_logo_pixel(x, y);
            out.push(b);
            out.push(g);
            out.push(r);
            out.push(a);
        }
    }

    // AND mask (all zeros since alpha channel handles transparency)
    out.resize(out.len() + and_row_bytes * h, 0u8);
    out
}

/// Evaluates the DriveSync geometric logo at normalized coordinates (x, y in 0..1):
/// plum squircle, sea-glass tray, marigold arrow. Same picture as src/logo.rs.
fn sample_logo_pixel(nx: f32, ny: f32) -> [u8; 4] {
    let cx = nx - 0.5;
    let cy = ny - 0.5;

    // Superellipse / squircle SDF: |x|^4 + |y|^4 <= r^4
    let r = 0.44_f32;
    let d_squircle = (cx.abs().powi(4) + cy.abs().powi(4)).powf(0.25) - r;
    if d_squircle > 0.015 {
        return [0, 0, 0, 0];
    }
    let aa_outer = (1.0 - (d_squircle / 0.015).clamp(0.0, 1.0)).clamp(0.0, 1.0);

    // Plum ground
    let t = (nx * 0.45 + ny * 0.55).clamp(0.0, 1.0);
    let mut r_c = 48.0 + 34.0 * (1.0 - t);
    let mut g_c = 26.0 + 20.0 * (1.0 - t);
    let mut b_c = 52.0 + 36.0 * (1.0 - t);

    // Light along the top edge
    if d_squircle > -0.025 {
        let rim = 1.0 - ((d_squircle + 0.012).abs() / 0.014).clamp(0.0, 1.0);
        let top_bias = (1.0 - ny * 0.85).clamp(0.2, 1.0);
        r_c += rim * top_bias * 90.0;
        g_c += rim * top_bias * 70.0;
        b_c += rim * top_bias * 92.0;
    }

    // Sea-glass tray
    let tray_y = 0.72;
    let in_tray = nx >= 0.23 && nx <= 0.77 && ny >= tray_y - 0.045 && ny <= tray_y + 0.045;
    let left_post = nx >= 0.23 && nx <= 0.305 && ny >= 0.56 && ny <= tray_y + 0.045;
    let right_post = nx >= 0.695 && nx <= 0.77 && ny >= 0.56 && ny <= tray_y + 0.045;
    if in_tray || left_post || right_post {
        r_c = 140.0;
        g_c = 217.0;
        b_c = 192.0;
    }

    // Marigold arrow
    let dx = (nx - 0.5).abs();
    let shaft = dx <= 0.045 && ny >= 0.26 && ny <= 0.59;
    // Chevron wings: from (0.5, 0.21) down to (0.31, 0.40) and (0.69, 0.40)
    let wing_dist = ((ny - 0.21) - dx).abs();
    let wing = ny >= 0.21 && ny <= 0.42 && dx <= 0.20 && wing_dist <= 0.055;
    if shaft || wing {
        let gy = ((ny - 0.21) / 0.38).clamp(0.0, 1.0);
        r_c = 255.0;
        g_c = 196.0 - gy * 24.0;
        b_c = 78.0 - gy * 40.0;
    }

    [
        r_c.clamp(0.0, 255.0) as u8,
        g_c.clamp(0.0, 255.0) as u8,
        b_c.clamp(0.0, 255.0) as u8,
        (aa_outer * 255.0) as u8,
    ]
}
