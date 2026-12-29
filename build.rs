fn main() {
    println!("cargo:rerun-if-changed=assets");
    let mut font = include_bytes!("assets/PretendardVariable.woff2").as_slice();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let original = woff2_patched::convert_woff2_to_ttf(&mut font).unwrap();
    std::fs::write(out.join("Pretendard.ttf"), &original).unwrap();
    for (name, tracking) in [("JACK UI", 1), ("JACK Compact", 2)] {
        let mut tracked = original.clone();
        track_ui_font(&mut tracked, name, tracking);
        std::fs::write(out.join(format!("{name}.ttf")), tracked).unwrap();
    }
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "JACK")
        .set("FileDescription", "JACK")
        .set("InternalName", "JACK")
        .set("OriginalFilename", "JACK.exe")
        .compile()
        .unwrap();
}

// GPUI uses the same advances for measurement, wrapping, hit-testing and painting.
// Adapted from LTAC. Only the main window uses the tracked families.
fn track_ui_font(font: &mut Vec<u8>, family: &str, percent: u16) {
    let read_u16 = |bytes: &[u8], offset| u16::from_be_bytes([bytes[offset], bytes[offset + 1]]);
    let read_u32 =
        |bytes: &[u8], offset| u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap());
    let record = |tag: &[u8; 4]| {
        (0..usize::from(read_u16(font, 4)))
            .map(|i| 12 + i * 16)
            .find(|&entry| &font[entry..entry + 4] == tag)
            .unwrap()
    };
    let head = record(b"head");
    let hhea = record(b"hhea");
    let hmtx = record(b"hmtx");
    let name = record(b"name");
    let table = |entry| read_u32(font, entry + 8) as usize;
    let (head_start, hhea_start, metrics_start, name_start) =
        (table(head), table(hhea), table(hmtx), table(name));
    let metric_count = usize::from(read_u16(font, hhea_start + 34));
    let spacing = (read_u16(font, head_start + 18) * percent + 50) / 100;
    let metrics = &mut font[metrics_start..metrics_start + metric_count * 4];
    let mut max_advance = 0;
    for metric in metrics.as_chunks_mut::<4>().0 {
        // Nonspacing marks must keep zero advance.
        let advance = read_u16(metric, 0);
        let advance = advance - spacing.min(advance.saturating_sub(1));
        metric[..2].copy_from_slice(&advance.to_be_bytes());
        max_advance = max_advance.max(advance);
    }
    font[hhea_start + 10..hhea_start + 12].copy_from_slice(&max_advance.to_be_bytes());

    // The upstream OFL reserves the Pretendard name. Rename the family and
    // variable instances while preserving credit, license and style metadata.
    let old_name = &font[name_start..name_start + read_u32(font, name + 12) as usize];
    assert_eq!(read_u16(old_name, 0), 0, "expected format-0 naming table");
    let strings = usize::from(read_u16(old_name, 4));
    let mut names = old_name[..strings].to_vec();
    for entry in (6..6 + usize::from(read_u16(old_name, 2)) * 12).step_by(12) {
        let start = strings + usize::from(read_u16(old_name, entry + 10));
        let length = usize::from(read_u16(old_name, entry + 8));
        let bytes = &old_name[start..start + length];
        let renamed;
        let bytes = match read_u16(old_name, entry + 6) {
            1 | 3 | 4 | 6 | 16 | 25 | 258 | 260 | 262 | 264 | 266 | 268 | 270 | 272 => {
                assert_eq!(read_u16(old_name, entry), 3, "expected Unicode font name");
                let units: Vec<_> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_be_bytes)
                    .collect();
                renamed = String::from_utf16(&units)
                    .unwrap()
                    .replace("Pretendard Variable", family)
                    .replace("PretendardVariable", &family.replace(' ', ""))
                    .encode_utf16()
                    .flat_map(u16::to_be_bytes)
                    .collect::<Vec<_>>();
                &renamed[..]
            }
            _ => bytes,
        };
        let offset = u16::try_from(names.len() - strings).expect("font name offset");
        let length = u16::try_from(bytes.len()).expect("font name length");
        names[entry + 8..entry + 10].copy_from_slice(&length.to_be_bytes());
        names[entry + 10..entry + 12].copy_from_slice(&offset.to_be_bytes());
        names.extend_from_slice(bytes);
    }
    let name_length = names.len() as u32;
    // Leave the remaining table offsets intact and move the rebuilt name table.
    let old_name_end = name_start + old_name.len();
    font[name_start..old_name_end].fill(0);
    font.resize(font.len().next_multiple_of(4), 0);
    let new_start = font.len() as u32;
    font.extend_from_slice(&names);
    font.resize(font.len().next_multiple_of(4), 0);
    font[name + 8..name + 12].copy_from_slice(&new_start.to_be_bytes());
    font[name + 12..name + 16].copy_from_slice(&name_length.to_be_bytes());
    font[head_start + 8..head_start + 12].fill(0);
    for entry in [head, hhea, hmtx, name] {
        let start = read_u32(font, entry + 8) as usize;
        let length = read_u32(font, entry + 12) as usize;
        let sum = checksum(&font[start..start + length]);
        font[entry + 4..entry + 8].copy_from_slice(&sum.to_be_bytes());
    }
    let adjustment = 0xB1B0_AFBA_u32.wrapping_sub(checksum(font));
    font[head_start + 8..head_start + 12].copy_from_slice(&adjustment.to_be_bytes());
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}
