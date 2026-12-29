//! JACK WebView2 extraction order, with a DPI-sized GPUI image cache.
use gpui::RenderImage;
use image::{RgbaImage, imageops::FilterType};
use std::sync::{Arc, Mutex};

pub(crate) struct AppIcon {
    source: RgbaImage,
    rendered: Mutex<Option<(u32, Arc<RenderImage>)>>,
}

pub(crate) const HEADER_SIZE: f32 = 28.;
pub(crate) fn header_logo(scale: f32) -> Arc<RenderImage> {
    // Decode once and rasterize at the exact physical header size. A large
    // texture sampled directly by the window would skip small details.
    static LOGO: std::sync::OnceLock<AppIcon> = std::sync::OnceLock::new();
    let logo = LOGO.get_or_init(|| AppIcon {
        source: image::load_from_memory_with_format(
            include_bytes!("../assets/logo.png"),
            image::ImageFormat::Png,
        )
        .expect("JACK logo")
        .into_rgba8(),
        rendered: Mutex::default(),
    });
    logo.for_size(HEADER_SIZE, scale)
}

impl AppIcon {
    pub(crate) fn load(path: &str) -> Option<Arc<Self>> {
        let source = apple_package(path).and_then(|app| app.icon()).or_else(|| {
            let raw = executable_icon(path)?;
            RgbaImage::from_raw(raw.width, raw.height, raw.rgba)
        })?;
        Some(Arc::new(Self {
            source,
            rendered: Mutex::default(),
        }))
    }

    pub(crate) fn for_scale(&self, scale: f32) -> Arc<RenderImage> {
        self.for_size(24., scale)
    }
    fn for_size(&self, logical: f32, scale: f32) -> Arc<RenderImage> {
        let side = (logical * scale).round().max(1.) as u32;
        let mut cache = self.rendered.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((size, image)) = &*cache
            && *size == side
        {
            return image.clone();
        }
        // Resample at the destination resolution before the D3D texture upload.
        // GPUI consumes BGRA, while the original extraction path returns RGBA.
        let mut pixels = image::DynamicImage::ImageRgba8(self.source.clone())
            .resize(side, side, FilterType::Lanczos3)
            .into_rgba8();
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let image = Arc::new(RenderImage::new([image::Frame::new(pixels)]));
        *cache = Some((side, image.clone()));
        image
    }
}

use std::path::Path;

struct AppleApp<'a> {
    root: &'a Path,
}

fn apple_package(path: &str) -> Option<AppleApp<'_>> {
    let executable = Path::new(path);
    let root = executable.parent()?;
    if !root
        .parent()?
        .file_name()?
        .to_str()?
        .eq_ignore_ascii_case("WindowsApps")
    {
        return None;
    }
    // Match the complete package name and publisher, never a substring or the
    // helper's basename alone. The version/architecture can change on update.
    let package = root.file_name()?.to_str()?.to_ascii_lowercase();
    let fields: Vec<_> = package.split('_').collect();
    if fields.len() != 5 || fields[4] != "nzyj5cx40ttqa" {
        return None;
    }
    let main_executable = match fields[0] {
        "appleinc.applemusicwin" => "applemusic.exe",
        "appleinc.appletvwin" => "appletv.exe",
        _ => return None,
    };
    let name = executable.file_name()?.to_str()?.to_ascii_lowercase();
    if name != "amplibraryagent.exe" && name != main_executable {
        return None;
    }
    Some(AppleApp { root })
}

impl AppleApp<'_> {
    fn icon(&self) -> Option<RgbaImage> {
        // Both packages declare Images/Square44x44Logo in AppxManifest.xml.
        // Prefer the full-color, unplated asset used for desktop app icons.
        [
            "Square44x44Logo.targetsize-256_altform-unplated.png",
            "Square44x44Logo.targetsize-256.png",
            "Square44x44Logo.scale-400.png",
            "Square44x44Logo.scale-200.png",
            "Square44x44Logo.scale-100.png",
            "Square44x44Logo.png",
        ]
        .into_iter()
        .find_map(|name| {
            let bytes = std::fs::read(self.root.join("Images").join(name)).ok()?;
            let image =
                image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?;
            Some(image.into_rgba8())
        })
    }
}

struct ExecutableIcon {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

#[path = "program_icons/executable_icon_resources.rs"]
mod icon_resources;

fn executable_icon(path: &str) -> Option<ExecutableIcon> {
    icon_resources::from_executable(path)
        .or_else(|| high_resolution_executable_icon(path))
        .or_else(|| legacy_executable_icon(path))
}

fn crop_transparent_padding(icon: ExecutableIcon) -> ExecutableIcon {
    let mut left = icon.width;
    let mut top = icon.height;
    let mut right = 0;
    let mut bottom = 0;
    for y in 0..icon.height {
        for x in 0..icon.width {
            if icon.rgba[((y * icon.width + x) * 4 + 3) as usize] > 8 {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
            }
        }
    }
    if left >= right
        || top >= bottom
        || (left == 0 && top == 0 && right == icon.width && bottom == icon.height)
    {
        return icon;
    }
    let width = right - left;
    let height = bottom - top;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in top..bottom {
        let start = ((y * icon.width + left) * 4) as usize;
        rgba.extend_from_slice(&icon.rgba[start..start + (width * 4) as usize]);
    }
    ExecutableIcon {
        width,
        height,
        rgba,
    }
}

fn high_resolution_executable_icon(path: &str) -> Option<ExecutableIcon> {
    use std::mem::size_of;
    use windows::{
        Win32::{
            Foundation::SIZE,
            Graphics::Gdi::{
                BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
                DeleteDC, DeleteObject, GetDIBits, GetObjectW, HGDIOBJ,
            },
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            UI::Shell::{
                IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK,
                SIIGBF_ICONONLY,
            },
        },
        core::PCWSTR,
    };

    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    struct Apartment(bool);
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }
    unsafe {
        let _apartment = Apartment(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok());
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let bitmap = factory
            .GetImage(
                SIZE { cx: 256, cy: 256 },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;
        let mut details = BITMAP::default();
        if GetObjectW(
            HGDIOBJ(bitmap.0),
            size_of::<BITMAP>() as i32,
            Some((&mut details as *mut BITMAP).cast()),
        ) == 0
            || !(1..=1024).contains(&details.bmWidth)
            || !(1..=1024).contains(&details.bmHeight)
        {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            return None;
        }
        let width = details.bmWidth.max(1) as u32;
        let height = details.bmHeight.max(1) as u32;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        if dc.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            return None;
        }
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            height,
            Some(rgba.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        if lines != height as i32 {
            return None;
        }
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Some(crop_transparent_padding(ExecutableIcon {
            width,
            height,
            rgba,
        }))
    }
}

fn legacy_executable_icon(path: &str) -> Option<ExecutableIcon> {
    use std::{ffi::c_void, mem::size_of, ptr::copy_nonoverlapping};
    use windows::{
        Win32::{
            Graphics::Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
                DIB_RGB_COLORS, DeleteDC, DeleteObject, HGDIOBJ, SelectObject,
            },
            UI::{
                Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW},
                WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx},
            },
        },
        core::PCWSTR,
    };

    const SIZE: i32 = 32;
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let mut info = SHFILEINFOW::default();
    let found = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            Default::default(),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if found == 0 || info.hIcon.0.is_null() {
        return None;
    }

    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.0.is_null() {
            let _ = DestroyIcon(info.hIcon);
            return None;
        }
        let bitmap_info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &bitmap_info, DIB_RGB_COLORS, &mut bits, None, 0);
        let Ok(bitmap) = bitmap else {
            let _ = DeleteDC(dc);
            let _ = DestroyIcon(info.hIcon);
            return None;
        };
        let old = SelectObject(dc, HGDIOBJ(bitmap.0));
        let drawn = DrawIconEx(dc, 0, 0, info.hIcon, SIZE, SIZE, 0, None, DI_NORMAL).is_ok();
        let _ = windows::Win32::Graphics::Gdi::GdiFlush();
        let mut bgra = vec![0u8; (SIZE * SIZE * 4) as usize];
        if drawn && !bits.is_null() {
            copy_nonoverlapping(bits.cast::<u8>(), bgra.as_mut_ptr(), bgra.len());
        }
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(dc);
        let _ = DestroyIcon(info.hIcon);
        drawn.then(|| {
            for pixel in bgra.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
                if pixel[3] == 0 && (pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0) {
                    pixel[3] = 255;
                }
            }
            ExecutableIcon {
                width: SIZE as u32,
                height: SIZE as u32,
                rgba: bgra,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_has_one_source_pixel_per_display_pixel() {
        for (scale, side) in [
            (1., 28),
            (1.25, 35),
            (1.5, 42),
            (1.75, 49),
            (2., 56),
            (3., 84),
        ] {
            let image = header_logo(scale);
            let size = image.size(0);
            assert_eq!((size.width.0, size.height.0), (side, side));
            assert!(Arc::ptr_eq(&image, &header_logo(scale)));
            let bytes = image.as_bytes(0).unwrap();
            assert!(
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] > 0 && p[3] < 255)
            );
        }
    }

    #[test]
    fn native_icon_keeps_large_resource_and_resamples_at_monitor_dpi() {
        let path = std::env::current_exe().unwrap();
        let icon = AppIcon::load(path.to_str().unwrap()).unwrap();
        assert!(icon.source.width() > 128 && icon.source.height() > 128);
        for (scale, side) in [(1., 24), (1.25, 30), (1.5, 36), (1.75, 42), (2., 48)] {
            let rendered = icon.for_scale(scale);
            let size = rendered.size(0);
            assert_eq!(size.width.0.max(size.height.0), side);
            assert!(Arc::ptr_eq(&rendered, &icon.for_scale(scale)));
        }
    }

    #[test]
    fn prefers_visible_detail_over_empty_padding_and_keeps_color() {
        let make = |side: u32, a| ExecutableIcon {
            width: side,
            height: side,
            rgba: [220, 50, 10, a].repeat((side * side) as usize),
        };
        let best =
            icon_resources::best_native_icon([make(256, 0), make(64, 255), make(32, 255)]).unwrap();
        assert_eq!(best.width, 64);
        let icon = AppIcon {
            source: RgbaImage::from_raw(64, 64, best.rgba).unwrap(),
            rendered: Mutex::default(),
        };
        assert_eq!(
            &icon.for_scale(1.75).as_bytes(0).unwrap()[..4],
            &[10, 50, 220, 255]
        );
    }

    #[test]
    fn packaged_helpers_require_the_original_publisher() {
        for package in ["AppleMusicWin", "AppleTVWin"] {
            let helper = format!(
                "C:/Program Files/WindowsApps/AppleInc.{package}_1.0_x64__nzyj5cx40ttqa/AMPLibraryAgent.exe"
            );
            assert!(apple_package(&helper).is_some());
            assert!(apple_package(&helper.replace("nzyj5cx40ttqa", "other")).is_none());
        }
    }
}
