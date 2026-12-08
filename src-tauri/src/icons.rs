use base64::{Engine as _, engine::general_purpose::STANDARD};

/// Returns a `data:image/png;base64,...` URL with the Windows shell icon for
/// the app associated with `ext`, or `None` if it can't be resolved.
#[tauri::command]
pub async fn get_file_icon(ext: String) -> Option<String> {
    let ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if ext.is_empty() || ext.len() > 10 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    tauri::async_runtime::spawn_blocking(move || icon_png(&ext))
        .await
        .ok()
        .flatten()
        .map(|png| format!("data:image/png;base64,{}", STANDARD.encode(png)))
}

#[cfg(not(windows))]
fn icon_png(_ext: &str) -> Option<Vec<u8>> {
    None
}

#[cfg(windows)]
fn icon_png(ext: &str) -> Option<Vec<u8>> {
    use std::mem::{size_of, zeroed};
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
    };
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
    use windows::core::PCWSTR;

    unsafe {
        // The file doesn't need to exist: USEFILEATTRIBUTES makes Windows
        // resolve the icon from the extension's registered association.
        let name: Vec<u16> = format!("file.{ext}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut info: SHFILEINFOW = zeroed();
        let ok = SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info as *mut SHFILEINFOW),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        );
        if ok == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let png = hicon_to_png(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        png
    }
}

#[cfg(windows)]
fn hicon_to_png(hicon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<Vec<u8>> {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use windows::Win32::Graphics::Gdi::{
        BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
        GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    unsafe fn read_bgra(hdc: windows::Win32::Graphics::Gdi::HDC, bmp: HBITMAP, w: i32, h: i32) -> Option<Vec<u8>> {
        unsafe {
            let mut bmi: BITMAPINFO = zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // negative = top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..zeroed()
            };
            let mut px = vec![0u8; (w * h * 4) as usize];
            let lines = GetDIBits(
                hdc,
                bmp,
                0,
                h as u32,
                Some(px.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines == 0 { None } else { Some(px) }
        }
    }

    unsafe {
        let mut ii: ICONINFO = zeroed();
        GetIconInfo(hicon, &mut ii).ok()?;

        let result = (|| {
            if ii.hbmColor.is_invalid() {
                return None; // monochrome icon: let the UI use its fallback
            }
            let mut bm: BITMAP = zeroed();
            if GetObjectW(
                HGDIOBJ(ii.hbmColor.0),
                size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut BITMAP as *mut c_void),
            ) == 0
            {
                return None;
            }
            let (w, h) = (bm.bmWidth, bm.bmHeight);
            if w <= 0 || h <= 0 {
                return None;
            }

            let hdc = GetDC(None);
            let color = read_bgra(hdc, ii.hbmColor, w, h);
            let mask = if ii.hbmMask.is_invalid() { None } else { read_bgra(hdc, ii.hbmMask, w, h) };
            ReleaseDC(None, hdc);

            let color = color?;
            let has_alpha = color.chunks_exact(4).any(|p| p[3] != 0);
            let mut rgba = Vec::with_capacity(color.len());
            for (i, p) in color.chunks_exact(4).enumerate() {
                let alpha = if has_alpha {
                    p[3]
                } else {
                    // Older icons: black pixel in the mask = opaque.
                    match &mask {
                        Some(m) if m[i * 4] == 0 => 255,
                        Some(_) => 0,
                        None => 255,
                    }
                };
                rgba.extend_from_slice(&[p[2], p[1], p[0], alpha]); // BGRA -> RGBA
            }

            let mut out = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut writer = enc.write_header().ok()?;
                writer.write_image_data(&rgba).ok()?;
            }
            Some(out)
        })();

        let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
        }
        result
    }
}