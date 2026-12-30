use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;

use async_trait::async_trait;
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{CoreError, Result};
use crate::explore::tools::{truncate_output, ExploreTool, ToolEnv};
use crate::llm::ToolDef;

const MAX_BLEND_DECOMPRESSED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ID_NAMES_PER_TYPE: usize = 60;

pub fn tools() -> Vec<Box<dyn ExploreTool>> {
    vec![Box::new(Inspect3DAssetTool)]
}

struct Inspect3DAssetTool;

#[async_trait]
impl ExploreTool for Inspect3DAssetTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "inspect_3d_asset".to_string(),
            description: "零外部依赖解析 3D 资产元数据（支持 .blend/.glb/.gltf/.obj/.fbx/.stl），提取版本、场景/集合/物体/材质/贴图引用清单及缩略图状态".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "相对 3D 文件路径" }
                },
                "required": ["path"]
            }),
        }
    }

    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String> {
        let rel = args
            .get("path")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("缺少 path 参数".to_string()))?;
        let path = env.resolve_read_path(rel)?;
        if !path.is_file() {
            return Err(CoreError::InvalidArgument(format!("不是文件: {rel}")));
        }
        let report = inspect_3d_file(&path, rel)?;
        Ok(truncate_output(&report, env.output_char_limit))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BlendSummary {
    pub version: String,
    pub compression: String,
    pub pointer_size: u8,
    pub has_thumbnail: bool,
    pub thumbnail_size: Option<(u32, u32)>,
    pub scenes: Vec<String>,
    pub collections: Vec<String>,
    pub objects: Vec<String>,
    pub meshes: Vec<String>,
    pub materials: Vec<String>,
    pub cameras: Vec<String>,
    pub lights: Vec<String>,
    pub images: Vec<String>,
    pub block_counts: BTreeMap<String, usize>,
}

impl BlendSummary {
    pub fn format_report(&self, rel: &str) -> String {
        let mut out = format!(
            "3D 资产: {rel}\n格式: Blender (.blend)\n版本: {}\n压缩: {}\n指针位宽: {}-bit\n内嵌缩略图: {}\n",
            self.version,
            self.compression,
            self.pointer_size * 8,
            match self.thumbnail_size {
                Some((w, h)) => format!("有 ({w}x{h})"),
                None if self.has_thumbnail => "有".to_string(),
                None => "无".to_string(),
            }
        );
        let sections = [
            ("Scene", &self.scenes),
            ("Collection", &self.collections),
            ("Object", &self.objects),
            ("Mesh", &self.meshes),
            ("Material", &self.materials),
            ("Camera", &self.cameras),
            ("Light", &self.lights),
            ("Image", &self.images),
        ];
        for (label, list) in sections {
            if !list.is_empty() {
                let shown: Vec<&str> = list.iter().take(30).map(|s| s.as_str()).collect();
                let extra = if list.len() > 30 {
                    format!(" …(+{})", list.len() - 30)
                } else {
                    String::new()
                };
                out.push_str(&format!("{label} ({}): {}{extra}\n", list.len(), shown.join(", ")));
            }
        }
        out
    }
}

pub fn inspect_3d_file(path: &Path, rel: &str) -> Result<String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "blend" => Ok(parse_blend_metadata(path)?.format_report(rel)),
        "glb" | "gltf" => inspect_gltf(path, rel),
        "obj" => inspect_obj(path, rel),
        "fbx" => inspect_fbx_header(path, rel),
        "stl" => inspect_stl_header(path, rel),
        _ => {
            let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            Ok(format!("3D 资产: {rel}\n格式: {ext}\n大小: {size} bytes\n（暂仅记录基础文件信息）"))
        }
    }
}

fn open_blend_reader(path: &Path) -> Result<(Box<dyn Read>, &'static str)> {
    let mut f = File::open(path)?;
    let mut magic = [0u8; 4];
    let n = f.read(&mut magic)?;
    let file = File::open(path)?;
    if n >= 2 && magic[0] == 0x1F && magic[1] == 0x8B {
        Ok((Box::new(GzDecoder::new(BufReader::new(file))), "gzip"))
    } else if n >= 4 && magic == [0x28, 0xB5, 0x2F, 0xFD] {
        // Blender 3.0+ writes concatenated seekable zstd frames (plus optional skippable seek table).
        let decompressed = decompress_zstd_frames(file, MAX_BLEND_DECOMPRESSED_BYTES as usize)?;
        Ok((Box::new(std::io::Cursor::new(decompressed)), "zstd"))
    } else {
        Ok((Box::new(BufReader::new(file)), "none"))
    }
}

/// Decompress concatenated standard zstd frames (skipping zstd skippable frames such as
/// Blender's seek table footer) up to `max_out_bytes`.
fn decompress_zstd_frames(mut file: File, max_out_bytes: usize) -> Result<Vec<u8>> {
    let mut compressed = Vec::new();
    file.read_to_end(&mut compressed)?;
    let mut pos = 0usize;
    let mut out = Vec::new();

    while pos + 4 <= compressed.len() && out.len() < max_out_bytes {
        let magic = u32::from_le_bytes([
            compressed[pos],
            compressed[pos + 1],
            compressed[pos + 2],
            compressed[pos + 3],
        ]);
        // Skip zstd skippable frames (0x184D2A50..=0x184D2A5F)
        if (0x184D_2A50..=0x184D_2A5F).contains(&magic) {
            if pos + 8 > compressed.len() {
                break;
            }
            let skip_len = u32::from_le_bytes([
                compressed[pos + 4],
                compressed[pos + 5],
                compressed[pos + 6],
                compressed[pos + 7],
            ]) as usize;
            pos = pos.saturating_add(8 + skip_len);
            continue;
        }
        // Standard zstd frame magic
        if magic != 0xFD2F_B528 {
            break;
        }

        let mut cur = std::io::Cursor::new(&compressed[pos..]);
        let mut decoder = ruzstd::decoding::FrameDecoder::new();
        decoder
            .init(&mut cur)
            .map_err(|e| CoreError::Internal(format!("初始化 zstd .blend 帧失败: {e}")))?;
        decoder
            .decode_blocks(&mut cur, ruzstd::decoding::BlockDecodingStrategy::All)
            .map_err(|e| CoreError::Internal(format!("解压 zstd .blend 块失败: {e}")))?;
        let mut frame_buf = Vec::new();
        let remain = max_out_bytes.saturating_sub(out.len());
        std::io::Read::take(&mut decoder, remain as u64).read_to_end(&mut frame_buf)?;
        let consumed = cur.position() as usize;
        if consumed == 0 {
            break;
        }
        pos += consumed;
        out.extend_from_slice(&frame_buf);
    }

    Ok(out)
}

#[derive(Debug)]
struct BlendHeader {
    ptr_size: u8,
    little_endian: bool,
    version: String,
    extended_bhead_v5: bool,
}

fn read_blend_header(r: &mut dyn Read) -> Result<BlendHeader> {
    let mut first12 = [0u8; 12];
    r.read_exact(&mut first12)
        .map_err(|e| CoreError::Internal(format!("读取 .blend 文件头失败: {e}")))?;
    if &first12[0..7] != b"BLENDER" {
        return Err(CoreError::InvalidArgument("不是合法的 .blend 文件（缺少 BLENDER 魔数）".to_string()));
    }
    // Blender 5.0+ uses a 17-byte header: `BLENDER` + 2-digit len + `-` + 2-digit fmt + endian + 4-digit version
    if first12[7].is_ascii_digit() && first12[8].is_ascii_digit() && first12[9] == b'-' {
        let hdr_len: usize = std::str::from_utf8(&first12[7..9])
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(17);
        let mut rest = vec![0u8; hdr_len.saturating_sub(12)];
        if !rest.is_empty() {
            r.read_exact(&mut rest)
                .map_err(|e| CoreError::Internal(format!("读取 Blender 5.x 文件头失败: {e}")))?;
        }
        let mut full = first12.to_vec();
        full.extend_from_slice(&rest);
        let endian_byte = full.get(12).copied().unwrap_or(b'v');
        let ver_raw = std::str::from_utf8(&full[13..full.len().min(17)]).unwrap_or("0500");
        let version = format_blender_version(ver_raw);
        return Ok(BlendHeader {
            ptr_size: 8,
            little_endian: endian_byte == b'v',
            version,
            extended_bhead_v5: true,
        });
    }

    let ptr_size = if first12[7] == b'-' { 8 } else { 4 };
    let little_endian = first12[8] != b'V';
    let ver_raw = std::str::from_utf8(&first12[9..12]).unwrap_or("000");
    let version = format_blender_version(ver_raw);
    Ok(BlendHeader {
        ptr_size,
        little_endian,
        version,
        extended_bhead_v5: false,
    })
}

fn format_blender_version(raw: &str) -> String {
    let trimmed = raw.trim_start_matches('0');
    if raw.len() == 4 {
        let major = raw[0..2].trim_start_matches('0');
        let minor = raw[2..4].trim_start_matches('0');
        format!(
            "{}.{}",
            if major.is_empty() { "0" } else { major },
            if minor.is_empty() { "0" } else { minor }
        )
    } else if raw.len() == 3 {
        let major = &raw[0..1];
        let minor = raw[1..3].trim_start_matches('0');
        format!("{major}.{}", if minor.is_empty() { "0" } else { minor })
    } else if trimmed.is_empty() {
        "unknown".to_string()
    } else {
        trimmed.to_string()
    }
}

fn read_u32(buf: &[u8], le: bool) -> u32 {
    if le {
        u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])
    } else {
        u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]])
    }
}

fn read_i32(buf: &[u8], le: bool) -> i32 {
    if le {
        i32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])
    } else {
        i32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]])
    }
}

fn read_u64(buf: &[u8], le: bool) -> u64 {
    if le {
        u64::from_le_bytes([buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7]])
    } else {
        u64::from_be_bytes([buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7]])
    }
}

/// Parse metadata and block ID names from a `.blend` file without launching Blender.
pub fn parse_blend_metadata(path: &Path) -> Result<BlendSummary> {
    let (mut reader, comp) = open_blend_reader(path)?;
    let hdr = read_blend_header(&mut *reader)?;
    let mut summary = BlendSummary {
        version: hdr.version,
        compression: comp.to_string(),
        pointer_size: hdr.ptr_size,
        ..Default::default()
    };

    let mut consumed = 0u64;
    loop {
        if consumed > MAX_BLEND_DECOMPRESSED_BYTES {
            break;
        }
        let mut code = [0u8; 4];
        if reader.read_exact(&mut code).is_err() {
            break;
        }
        let size: u64;
        if hdr.extended_bhead_v5 {
            let mut rest = [0u8; 28]; // sdna_nr(4) + old(8) + len(8) + nr(8)
            if reader.read_exact(&mut rest).is_err() {
                break;
            }
            size = read_u64(&rest[12..20], hdr.little_endian);
            consumed += 32;
        } else {
            let mut sz_buf = [0u8; 4];
            if reader.read_exact(&mut sz_buf).is_err() {
                break;
            }
            size = read_u32(&sz_buf, hdr.little_endian) as u64;
            let mut skip_buf = [0u8; 16];
            let skip_len = hdr.ptr_size as usize + 8; // old + sdna_nr + nr
            if reader.read_exact(&mut skip_buf[..skip_len]).is_err() {
                break;
            }
            consumed += 8 + skip_len as u64;
        }

        let code_str = String::from_utf8_lossy(&code)
            .trim_end_matches('\0')
            .to_string();
        if code_str == "ENDB" {
            break;
        }
        *summary.block_counts.entry(code_str.clone()).or_insert(0) += 1;
        consumed += size;

        if code_str == "TEST" && size >= 8 && size <= 16 * 1024 * 1024 {
            let mut data = vec![0u8; size as usize];
            if reader.read_exact(&mut data).is_ok() {
                let w = read_i32(&data[0..4], hdr.little_endian);
                let h = read_i32(&data[4..8], hdr.little_endian);
                if w > 0 && h > 0 && (w as u64) * (h as u64) * 4 + 8 <= size {
                    summary.has_thumbnail = true;
                    summary.thumbnail_size = Some((w as u32, h as u32));
                }
            }
            continue;
        }

        let interesting = matches!(
            code_str.as_str(),
            "SC" | "GR" | "OB" | "ME" | "MA" | "CA" | "LA" | "IM"
        );
        if interesting && size >= (hdr.ptr_size as u64 * 2 + 4) && size <= 2 * 1024 * 1024 {
            let mut data = vec![0u8; size as usize];
            if reader.read_exact(&mut data).is_ok() {
                if let Some(name) = extract_id_name(&data, hdr.ptr_size as usize, &code_str) {
                    let target = match code_str.as_str() {
                        "SC" => &mut summary.scenes,
                        "GR" => &mut summary.collections,
                        "OB" => &mut summary.objects,
                        "ME" => &mut summary.meshes,
                        "MA" => &mut summary.materials,
                        "CA" => &mut summary.cameras,
                        "LA" => &mut summary.lights,
                        "IM" => &mut summary.images,
                        _ => continue,
                    };
                    if target.len() < MAX_ID_NAMES_PER_TYPE && !target.contains(&name) {
                        target.push(name);
                    }
                }
            } else {
                break;
            }
            continue;
        }

        // Skip block body safely
        let mut limited = (&mut *reader).take(size);
        let mut sink = std::io::sink();
        if std::io::copy(&mut limited, &mut sink).is_err() {
            break;
        }
    }

    Ok(summary)
}

/// Extract embedded `TEST` thumbnail RGBA buffer from a `.blend` file and save it as a PNG.
/// Returns `Ok(Some((width, height)))` when a thumbnail exists, `Ok(None)` when absent.
pub fn extract_blend_thumbnail(blend_path: &Path, out_png: &Path) -> Result<Option<(u32, u32)>> {
    let (mut reader, _) = open_blend_reader(blend_path)?;
    let hdr = read_blend_header(&mut *reader)?;
    let mut consumed = 0u64;

    loop {
        if consumed > MAX_BLEND_DECOMPRESSED_BYTES {
            return Ok(None);
        }
        let mut code = [0u8; 4];
        if reader.read_exact(&mut code).is_err() {
            return Ok(None);
        }
        let size: u64;
        if hdr.extended_bhead_v5 {
            let mut rest = [0u8; 28];
            if reader.read_exact(&mut rest).is_err() {
                return Ok(None);
            }
            size = read_u64(&rest[12..20], hdr.little_endian);
            consumed += 32;
        } else {
            let mut sz_buf = [0u8; 4];
            if reader.read_exact(&mut sz_buf).is_err() {
                return Ok(None);
            }
            size = read_u32(&sz_buf, hdr.little_endian) as u64;
            let mut skip_buf = [0u8; 16];
            let skip_len = hdr.ptr_size as usize + 8;
            if reader.read_exact(&mut skip_buf[..skip_len]).is_err() {
                return Ok(None);
            }
            consumed += 8 + skip_len as u64;
        }

        if &code == b"ENDB" {
            return Ok(None);
        }
        consumed += size;

        if &code == b"TEST" && size >= 8 && size <= 16 * 1024 * 1024 {
            let mut data = vec![0u8; size as usize];
            reader.read_exact(&mut data)?;
            let w = read_i32(&data[0..4], hdr.little_endian);
            let h = read_i32(&data[4..8], hdr.little_endian);
            if w <= 0 || h <= 0 {
                return Ok(None);
            }
            let w = w as u32;
            let h = h as u32;
            let expected = (w as usize) * (h as usize) * 4;
            if data.len() < 8 + expected {
                return Ok(None);
            }
            // Blender stores TEST preview rows bottom-up; flip vertically for standard PNG.
            let raw = &data[8..8 + expected];
            let mut img_buf = image::RgbaImage::new(w, h);
            let row_bytes = (w as usize) * 4;
            for y in 0..h {
                let src_row = (h - 1 - y) as usize;
                let src = &raw[src_row * row_bytes..(src_row + 1) * row_bytes];
                for x in 0..w {
                    let i = (x as usize) * 4;
                    img_buf.put_pixel(x, y, image::Rgba([src[i], src[i + 1], src[i + 2], src[i + 3]]));
                }
            }
            if let Some(parent) = out_png.parent() {
                fs::create_dir_all(parent)?;
            }
            img_buf
                .save(out_png)
                .map_err(|e| CoreError::Internal(format!("保存 .blend 缩略图失败: {e}")))?;
            return Ok(Some((w, h)));
        }

        let mut limited = (&mut *reader).take(size);
        let mut sink = std::io::sink();
        if std::io::copy(&mut limited, &mut sink).is_err() {
            return Ok(None);
        }
    }
}

fn extract_id_name(data: &[u8], ptr_size: usize, code: &str) -> Option<String> {
    if code.len() != 2 {
        return None;
    }
    let prefix = code.as_bytes();
    // Classic Blender (<=4.x): `ID.name` starts immediately after `next` and `prev` pointers.
    let classic_offset = ptr_size * 2;
    if let Some(name) = try_read_id_name_at(data, classic_offset, prefix) {
        return Some(name);
    }
    // Blender 5.x (shifted struct ID fields, e.g. `orig_id` / `newid` / `lib` pointers):
    // scan early header region (usually within first 128 bytes) for the 2-byte ID prefix.
    let search_end = data.len().min(128);
    for off in 0..search_end.saturating_sub(3) {
        if data[off] == prefix[0] && data[off + 1] == prefix[1] {
            // Require leading alignment (null byte before prefix or offset == 0)
            if off == 0 || data[off - 1] == 0 {
                if let Some(name) = try_read_id_name_at(data, off, prefix) {
                    return Some(name);
                }
            }
        }
    }
    None
}

fn try_read_id_name_at(data: &[u8], offset: usize, prefix: &[u8]) -> Option<String> {
    if offset + 3 > data.len() {
        return None;
    }
    if data[offset] != prefix[0] || data[offset + 1] != prefix[1] {
        return None;
    }
    let max_end = (offset + 66).min(data.len());
    let slice = &data[offset + 2..max_end];
    let nul = slice.iter().position(|&b| b == 0)?;
    if nul == 0 {
        return None;
    }
    let raw = std::str::from_utf8(&slice[..nul]).ok()?;
    let clean = raw.trim();
    if clean.is_empty()
        || !clean
            .chars()
            .all(|c| !c.is_control())
        || !clean
            .chars()
            .next()
            .map(|c| c.is_alphanumeric() || c == '_')
            .unwrap_or(false)
    {
        return None;
    }
    Some(clean.to_string())
}

fn inspect_gltf(path: &Path, rel: &str) -> Result<String> {
    let bytes = fs::read(path)?;
    let g = gltf::Gltf::from_slice(&bytes)
        .map_err(|e| CoreError::Internal(format!("解析 glTF/GLB '{rel}' 失败: {e}")))?;
    let mut out = format!("3D 资产: {rel}\n格式: glTF/GLB 2.0\n");
    out.push_str(&format!(
        "统计: 场景 {} / 节点 {} / 网格 {} / 材质 {} / 贴图 {} / 动画 {}\n",
        g.scenes().count(),
        g.nodes().count(),
        g.meshes().count(),
        g.materials().count(),
        g.images().count(),
        g.animations().count(),
    ));
    let mesh_names: Vec<String> = g
        .meshes()
        .filter_map(|m| m.name().map(|s| s.to_string()))
        .take(30)
        .collect();
    if !mesh_names.is_empty() {
        out.push_str(&format!("网格名称: {}\n", mesh_names.join(", ")));
    }
    let mat_names: Vec<String> = g
        .materials()
        .filter_map(|m| m.name().map(|s| s.to_string()))
        .take(30)
        .collect();
    if !mat_names.is_empty() {
        out.push_str(&format!("材质名称: {}\n", mat_names.join(", ")));
    }
    let node_names: Vec<String> = g
        .nodes()
        .filter_map(|n| n.name().map(|s| s.to_string()))
        .take(30)
        .collect();
    if !node_names.is_empty() {
        out.push_str(&format!("节点名称: {}\n", node_names.join(", ")));
    }
    Ok(out)
}

fn inspect_obj(path: &Path, rel: &str) -> Result<String> {
    let content = fs::read_to_string(path)?;
    let mut verts = 0usize;
    let mut faces = 0usize;
    let mut objects = Vec::new();
    let mut mtllibs = Vec::new();
    for line in content.lines() {
        let t = line.trim();
        if t.starts_with("v ") {
            verts += 1;
        } else if t.starts_with("f ") {
            faces += 1;
        } else if let Some(name) = t.strip_prefix("o ").or_else(|| t.strip_prefix("g ")) {
            if objects.len() < 30 {
                objects.push(name.trim().to_string());
            }
        } else if let Some(lib) = t.strip_prefix("mtllib ") {
            mtllibs.push(lib.trim().to_string());
        }
    }
    let mut out = format!("3D 资产: {rel}\n格式: Wavefront OBJ\n顶点: {verts} / 面: {faces}\n");
    if !objects.is_empty() {
        out.push_str(&format!("对象/组: {}\n", objects.join(", ")));
    }
    if !mtllibs.is_empty() {
        out.push_str(&format!("材质库: {}\n", mtllibs.join(", ")));
    }
    Ok(out)
}

fn inspect_fbx_header(path: &Path, rel: &str) -> Result<String> {
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut f = File::open(path)?;
    let mut buf = [0u8; 32];
    let n = f.read(&mut buf)?;
    let is_binary = buf[..n].starts_with(b"Kaydara FBX Binary");
    let kind = if is_binary { "二进制 FBX" } else { "ASCII FBX" };
    Ok(format!("3D 资产: {rel}\n格式: {kind}\n大小: {size} bytes\n"))
}

fn inspect_stl_header(path: &Path, rel: &str) -> Result<String> {
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut f = File::open(path)?;
    let mut buf = [0u8; 84];
    let n = f.read(&mut buf)?;
    if n == 84 {
        let tris = u32::from_le_bytes([buf[80], buf[81], buf[82], buf[83]]);
        if 84u64 + (tris as u64) * 50 == size {
            return Ok(format!(
                "3D 资产: {rel}\n格式: 二进制 STL\n三角面数: {tris}\n大小: {size} bytes\n"
            ));
        }
    }
    Ok(format!("3D 资产: {rel}\n格式: STL\n大小: {size} bytes\n"))
}
