use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tracing::warn;

use crate::config::Config;
use crate::model::Graph;

const ROUTER_ICON: &[u8] = include_bytes!("../web/icons/router.svg");
const DEVICE_ICON: &[u8] = include_bytes!("../web/icons/device.svg");

pub fn copy_all(cfg: &Config, graph: &mut Graph, warnings: &mut Vec<String>) -> Result<()> {
    let out = cfg.output_dir();
    let assets = out.join("assets");
    std::fs::create_dir_all(assets.join("icons"))
        .with_context(|| format!("creating {}", assets.display()))?;

    write_if_changed(&assets.join("icons/router.svg"), ROUTER_ICON)?;
    write_if_changed(&assets.join("icons/device.svg"), DEVICE_ICON)?;

    let mut icons = HashMap::new();
    for r in &cfg.routers {
        icons.insert(r.name.clone(), r.icon.clone());
    }
    for d in &cfg.devices {
        icons.insert(d.name.clone(), d.icon.clone());
    }

    let mut used: HashMap<String, usize> = HashMap::new();
    let mut cache: HashMap<PathBuf, String> = HashMap::new();
    for node in &mut graph.nodes {
        let fallback = if node.kind == "device" {
            "assets/icons/device.svg"
        } else {
            "assets/icons/router.svg"
        };
        let Some(path) = icons.get(&node.id) else {
            node.icon = fallback.into();
            continue;
        };
        let Some(path) = path else {
            node.icon = fallback.into();
            continue;
        };
        if let Some(name) = cache.get(path) {
            node.icon = format!("assets/icons/{name}");
            continue;
        }
        match copy_icon(path, &assets.join("icons"), &mut used) {
            Ok(name) => {
                cache.insert(path.clone(), name.clone());
                node.icon = format!("assets/icons/{name}");
            }
            Err(e) => {
                let msg = format!("icon {}: {e}", path.display());
                warn!("{msg}");
                warnings.push(msg);
                node.icon = fallback.into();
            }
        }
    }

    let mut light_size = None;
    if let Some(light) = &cfg.global.background_light
        && let Some((asset, size)) = copy_background(light, &assets, "light", warnings)
    {
        graph.background_light = Some(asset);
        if let Some(size) = size {
            light_size = Some(size);
            graph.canvas = [size.0, size.1];
        }
    }
    if let Some(dark) = &cfg.global.background_dark
        && let Some((asset, size)) = copy_background(dark, &assets, "dark", warnings)
    {
        graph.background_dark = Some(asset);
        if let Some(size) = size {
            if let Some(light) = light_size
                && light != size
            {
                let msg = format!(
                    "background dimensions differ: light {}x{}, dark {}x{}",
                    light.0, light.1, size.0, size.1
                );
                warn!("{msg}");
                warnings.push(msg);
            }
            if light_size.is_none() {
                graph.canvas = [size.0, size.1];
            }
        }
    }
    if graph.background_dark.is_none() {
        graph.background_dark = graph.background_light.clone();
    }
    Ok(())
}

fn copy_icon(path: &Path, dir: &Path, used: &mut HashMap<String, usize>) -> Result<String> {
    let bytes = std::fs::read(path)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if !matches!(ext.as_str(), "svg" | "png" | "jpg" | "jpeg" | "webp") {
        anyhow::bail!("unsupported icon format '{}'", ext);
    }
    let stem = sanitize(path.file_stem().and_then(|s| s.to_str()).unwrap_or("icon"));
    let base = format!("{stem}.{ext}");
    let n = used.entry(base.clone()).or_insert(0);
    *n += 1;
    let name = if *n == 1 {
        base
    } else {
        format!("{stem}-{}.{ext}", *n)
    };
    write_if_changed(&dir.join(&name), &bytes)?;
    Ok(name)
}

fn copy_background(
    path: &Path,
    assets: &Path,
    theme: &str,
    warnings: &mut Vec<String>,
) -> Option<(String, Option<(u32, u32)>)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "svg") {
        let msg = format!("background {}: unsupported format", path.display());
        warn!("{msg}");
        warnings.push(msg);
        return None;
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            let msg = format!("background {}: {e}", path.display());
            warn!("{msg}");
            warnings.push(msg);
            return None;
        }
    };
    let size = image_size(&bytes, &ext);
    if size.is_none() {
        let msg = format!("background {}: unknown dimensions", path.display());
        warn!("{msg}");
        warnings.push(msg);
    }
    let name = format!("background-{theme}.{ext}");
    if let Err(e) = write_if_changed(&assets.join(&name), &bytes) {
        let msg = format!("background {}: {e}", path.display());
        warn!("{msg}");
        warnings.push(msg);
        return None;
    }
    Some((format!("assets/{name}"), size))
}

fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Ok(old) = std::fs::read(path)
        && old == bytes
    {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn sanitize(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if out.is_empty() || out == "." || out == ".." {
        "icon".into()
    } else {
        out
    }
}

fn image_size(bytes: &[u8], ext: &str) -> Option<(u32, u32)> {
    match ext {
        "png" => png_size(bytes),
        "jpg" | "jpeg" => jpeg_size(bytes),
        "webp" => webp_size(bytes),
        "svg" => svg_size(bytes),
        _ => None,
    }
}

fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || &b[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    Some((
        u32::from_be_bytes(b[16..20].try_into().ok()?),
        u32::from_be_bytes(b[20..24].try_into().ok()?),
    ))
}

fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 4 || b[0] != 0xff || b[1] != 0xd8 {
        return None;
    }
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xff {
            i += 1;
            continue;
        }
        let marker = b[i + 1];
        if marker == 0xd8 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

fn webp_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 30 || &b[..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return None;
    }
    match &b[12..16] {
        b"VP8X" => {
            let w = 1 + u32::from_le_bytes([b[24], b[25], b[26], 0]);
            let h = 1 + u32::from_le_bytes([b[27], b[28], b[29], 0]);
            Some((w, h))
        }
        b"VP8 " => {
            let w = u16::from_le_bytes([b[26], b[27]]) as u32 & 0x3fff;
            let h = u16::from_le_bytes([b[28], b[29]]) as u32 & 0x3fff;
            Some((w, h))
        }
        b"VP8L" => {
            let bits = u32::from_le_bytes([b[21], b[22], b[23], b[24]]);
            let w = (bits & 0x3fff) + 1;
            let h = ((bits >> 14) & 0x3fff) + 1;
            Some((w, h))
        }
        _ => None,
    }
}

fn svg_size(b: &[u8]) -> Option<(u32, u32)> {
    let text = String::from_utf8_lossy(&b[..b.len().min(4096)]);
    let attr = |name: &str| -> Option<u32> {
        let idx = text.find(name)?;
        let tail = &text[idx + name.len()..];
        let start = tail.find('"')? + 1;
        let end = tail[start..].find('"')? + start;
        tail[start..end]
            .trim_end_matches("px")
            .parse::<f64>()
            .ok()
            .map(|v| v.round() as u32)
    };
    if let (Some(w), Some(h)) = (attr("width="), attr("height=")) {
        return Some((w, h));
    }
    let idx = text.find("viewBox=")?;
    let tail = &text[idx + 8..];
    let start = tail.find('"')? + 1;
    let end = tail[start..].find('"')? + start;
    let nums: Vec<f64> = tail[start..end]
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect();
    if nums.len() == 4 {
        return Some((nums[2] as u32, nums[3] as u32));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_dimensions() {
        let mut b = vec![0u8; 24];
        b[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        b[16..20].copy_from_slice(&640u32.to_be_bytes());
        b[20..24].copy_from_slice(&480u32.to_be_bytes());
        assert_eq!(png_size(&b), Some((640, 480)));
    }

    #[test]
    fn shapless_svg_viewbox() {
        let svg = br#"<svg viewBox="0 0 1200 800"></svg>"#;
        assert_eq!(svg_size(svg), Some((1200, 800)));
    }

    #[test]
    fn sanitizes_icons() {
        assert_eq!(sanitize("../bad name"), "..-bad-name");
    }
}
