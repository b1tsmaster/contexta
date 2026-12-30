use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine;
use image::imageops::FilterType;
use image::{GenericImageView, ImageFormat};
use serde_json::{json, Value};
use xxhash_rust::xxh3::xxh3_64;

use crate::error::{CoreError, Result};
use crate::explore::tools::creative3d::extract_blend_thumbnail;
use crate::explore::tools::{is_within_root, truncate_output, ExploreTool, ToolEnv};
use crate::llm::{ChatOptions, ToolDef};

const MAX_IMAGE_DIM: u32 = 1024;
const BLENDER_RENDER_TIMEOUT: Duration = Duration::from_secs(25);

pub fn tools(include_blend_render: bool) -> Vec<Box<dyn ExploreTool>> {
    let mut list: Vec<Box<dyn ExploreTool>> = Vec::new();
    if include_blend_render {
        list.push(Box::new(RenderBlendPreviewTool));
    }
    list.push(Box::new(DescribeVisualTool));
    list
}

struct RenderBlendPreviewTool;

#[async_trait]
impl ExploreTool for RenderBlendPreviewTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "render_blend_preview".to_string(),
            description: "为 .blend 文件生成 PNG 预览图（优先提取内嵌缩略图；若本机安装了 Blender 则无头渲染高清 768x768 预览图并缓存），返回可用于 describe_visual 的预览路径".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "相对 .blend 文件路径" },
                    "high_res": { "type": "boolean", "description": "是否优先尝试调用本机 Blender 渲染高清图，默认 true" }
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
        let high_res = args.get("high_res").and_then(|v| v.as_bool()).unwrap_or(true);
        let blend_path = env.resolve_read_path(rel)?;
        let res = generate_blend_preview(&blend_path, rel, &env.previews_dir, &env.blender_path, high_res)?;
        Ok(res.format_message())
    }
}

pub struct PreviewResult {
    pub preview_path: Option<PathBuf>,
    pub source: &'static str, // "blender_render" | "embedded_thumb" | "none"
    pub note: String,
}

impl PreviewResult {
    pub fn format_message(&self) -> String {
        match &self.preview_path {
            Some(p) => format!(
                "已生成预览图（来源: {}）: {}\n说明: {}\n提示：可调用 describe_visual 传入该路径查看画面内容。",
                self.source,
                p.display(),
                self.note
            ),
            None => format!("未能生成预览图: {}", self.note),
        }
    }
}

pub fn generate_blend_preview(
    blend_path: &Path,
    rel: &str,
    previews_dir: &Path,
    configured_blender: &str,
    prefer_high_res: bool,
) -> Result<PreviewResult> {
    fs::create_dir_all(previews_dir)?;
    let key = format!("{:016x}", xxh3_64(rel.as_bytes()));
    let hd_out = previews_dir.join(format!("{key}_hd.png"));
    let thumb_out = previews_dir.join(format!("{key}_thumb.png"));

    // Check cached HD render first
    if prefer_high_res && hd_out.exists() {
        return Ok(PreviewResult {
            preview_path: Some(hd_out),
            source: "blender_render",
            note: "复用已缓存的 Blender 高清预览图".to_string(),
        });
    }

    // Level 2: headless Blender render if installed
    if prefer_high_res {
        if let Some(blender_exe) = find_blender_executable(configured_blender) {
            match run_blender_headless_render(&blender_exe, blend_path, &hd_out) {
                Ok(()) if hd_out.exists() => {
                    return Ok(PreviewResult {
                        preview_path: Some(hd_out),
                        source: "blender_render",
                        note: format!("使用本机 Blender ({}) 无头渲染 768x768 预览图成功", blender_exe.display()),
                    });
                }
                Ok(()) => {}
                Err(e) => {
                    tracing::warn!("Blender 无头渲染失败，回退内嵌缩略图: {e}");
                }
            }
        }
    }

    // Level 1: pure-Rust embedded TEST thumbnail
    if thumb_out.exists() {
        return Ok(PreviewResult {
            preview_path: Some(thumb_out),
            source: "embedded_thumb",
            note: "复用已缓存的 .blend 内嵌缩略图".to_string(),
        });
    }
    match extract_blend_thumbnail(blend_path, &thumb_out) {
        Ok(Some((w, h))) => Ok(PreviewResult {
            preview_path: Some(thumb_out),
            source: "embedded_thumb",
            note: format!("已从 .blend 二进制 TEST 块提取内嵌缩略图 ({w}x{h})"),
        }),
        Ok(None) => Ok(PreviewResult {
            preview_path: None,
            source: "none",
            note: "未检测到本机 Blender，且该 .blend 文件不含内嵌 TEST 缩略图；仅保留结构化元数据。".to_string(),
        }),
        Err(e) => Ok(PreviewResult {
            preview_path: None,
            source: "none",
            note: format!("提取内嵌缩略图失败: {e}"),
        }),
    }
}

/// Auto-detect `blender.exe` from explicit config, `PATH`, or common Windows install locations.
pub fn find_blender_executable(configured: &str) -> Option<PathBuf> {
    let trimmed = configured.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Some(p);
        }
    }

    // Check PATH
    let exe_name = if cfg!(windows) { "blender.exe" } else { "blender" };
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    #[cfg(windows)]
    {
        for base in [
            r"C:\Program Files\Blender Foundation",
            r"D:\Program Files\Blender Foundation",
        ] {
            let dir = Path::new(base);
            if let Ok(entries) = fs::read_dir(dir) {
                let mut candidates: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path().join("blender.exe"))
                    .filter(|p| p.is_file())
                    .collect();
                candidates.sort();
                if let Some(latest) = candidates.pop() {
                    return Some(latest);
                }
            }
        }
    }
    None
}

fn run_blender_headless_render(blender_exe: &Path, blend_path: &Path, out_png: &Path) -> Result<()> {
    let out_str = out_png.to_string_lossy().replace('\\', "/");
    let py = format!(
        "import bpy; s=bpy.context.scene; \
         s.render.engine='BLENDER_WORKBENCH'; \
         s.render.resolution_x=768; s.render.resolution_y=768; \
         s.render.image_settings.file_format='PNG'; \
         s.render.filepath=r'{out_str}'; \
         (None if s.camera else bpy.ops.object.camera_add(location=(7,-7,5), rotation=(1.1,0,0.785))); \
         s.camera = s.camera or [o for o in bpy.data.objects if o.type=='CAMERA'][0]; \
         bpy.ops.render.render(write_still=True)"
    );

    let mut cmd = Command::new(blender_exe);
    cmd.args(["-b"])
        .arg(blend_path)
        .args(["--factory-startup", "--python-expr", &py])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .stdin(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::Internal(format!("启动 Blender 失败: {e}")))?;
    let deadline = Instant::now() + BLENDER_RENDER_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                return Err(CoreError::Internal(format!("Blender 退出异常: {status}")));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CoreError::Internal("Blender 无头渲染超时（25s），已终止".to_string()));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(CoreError::Internal(format!("等待 Blender 进程失败: {e}")));
            }
        }
    }
}

struct DescribeVisualTool;

#[async_trait]
impl ExploreTool for DescribeVisualTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "describe_visual".to_string(),
            description: "调用视觉模型子调用看懂图片或 .blend 预览图内容，返回简洁文字描述（不会将图片塞入主对话历史）".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "沙箱内的相对图片路径，或 render_blend_preview 返回的缓存预览路径" },
                    "question": { "type": "string", "description": "可选：重点关注的问题，例如 '场景主体、风格与材质特点'" }
                },
                "required": ["path"]
            }),
        }
    }

    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String> {
        let raw_path = args
            .get("path")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("缺少 path 参数".to_string()))?;
        let question = args
            .get("question")
            .and_then(|v| v.as_str())
            .unwrap_or("请用简洁中文描述这张画面的主体内容、构图/场景元素、色彩风格、材质特征以及可见文字。");

        // Allow either relative sandbox path OR generated preview inside `env.previews_dir`
        let img_path = if Path::new(raw_path).is_absolute() {
            let canon = fs::canonicalize(raw_path)
                .map_err(|_| CoreError::NotFound(format!("预览图不存在: {raw_path}")))?;
            let preview_root = fs::canonicalize(&env.previews_dir)
                .unwrap_or_else(|_| env.previews_dir.clone());
            if !is_within_root(&canon, &preview_root) {
                return Err(CoreError::Forbidden(format!(
                    "只允许查看沙箱内图片或本源缓存预览图: {raw_path}"
                )));
            }
            canon
        } else {
            env.resolve_read_path(raw_path)?
        };

        let meta = fs::metadata(&img_path)?;
        let cache_key = format!("{}@{}", raw_path.replace('\\', "/"), meta.len());
        if let Some(cached) = env.visual_cache.lock().unwrap().get(&cache_key).cloned() {
            return Ok(truncate_output(&cached, env.output_char_limit));
        }

        let Some(ref vlm) = env.vision_client else {
            let dims = image::image_dimensions(&img_path)
                .map(|(w, h)| format!("{w}x{h}"))
                .unwrap_or_else(|_| "未知尺寸".to_string());
            return Ok(format!(
                "视觉模型未配置，已保留图片元数据与路径（{raw_path}, {dims}, {} bytes）。可在设置中配置视觉模型（或本地 mmproj）以启用看图描述。",
                meta.len()
            ));
        };

        let (data_url, w, h) = encode_image_data_url(&img_path, MAX_IMAGE_DIM)?;
        let desc = vlm
            .describe_image(
                &data_url,
                question,
                &ChatOptions {
                    temperature: 0.2,
                    max_tokens: 512,
                    timeout_secs: 90,
                    ..Default::default()
                },
            )
            .await?;

        let result = format!("图片 '{raw_path}' ({w}x{h}) 视觉分析：\n{desc}");
        env.visual_cache
            .lock()
            .unwrap()
            .insert(cache_key, result.clone());
        Ok(truncate_output(&result, env.output_char_limit))
    }
}

pub fn encode_image_data_url(path: &Path, max_dim: u32) -> Result<(String, u32, u32)> {
    let img = image::open(path)
        .map_err(|e| CoreError::Internal(format!("解码图片 '{}' 失败: {e}", path.display())))?;
    let (orig_w, orig_h) = img.dimensions();
    let resized = if orig_w > max_dim || orig_h > max_dim {
        img.resize(max_dim, max_dim, FilterType::Triangle)
    } else {
        img
    };
    let mut buf = Cursor::new(Vec::new());
    resized
        .write_to(&mut buf, ImageFormat::Png)
        .map_err(|e| CoreError::Internal(format!("编码 PNG 失败: {e}")))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());
    Ok((format!("data:image/png;base64,{b64}"), orig_w, orig_h))
}
