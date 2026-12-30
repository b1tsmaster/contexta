#![cfg(feature = "explore")]

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use contexta_core::explore::plan::apply_explore_plan;
use contexta_core::explore::tools::creative3d::{extract_blend_thumbnail, parse_blend_metadata};
use contexta_core::explore::tools::vision::{find_blender_executable, generate_blend_preview};
use contexta_core::explore::{
    profile_folder, EmbeddedExploreBackend, ExploreBackend, ExploreContext, ExploreRunnerOptions,
};
use contexta_core::index::IndexHandle;
use contexta_core::llm::{LlmClient, ToolCallMode};
use contexta_core::paths::Home;
use contexta_core::registry::Registry;
use tempfile::TempDir;

struct ServerGuard {
    child: Child,
    base_url: String,
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn find_local_llama() -> Option<(PathBuf, PathBuf)> {
    let root = workspace_root();
    let exe = root.join("target/debug/bin/llama/llama-server.exe");
    let model = root.join("target/debug/models/MiniCPM5-2B-Q4_K_M.gguf");
    if exe.is_file() && model.is_file() {
        Some((exe, model))
    } else {
        None
    }
}

fn pick_free_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let p = l.local_addr().unwrap().port();
    drop(l);
    p
}

async fn start_llama_server(exe: &Path, model: &Path) -> ServerGuard {
    let port = pick_free_port();
    let base_url = format!("http://127.0.0.1:{port}");
    let mut cmd = Command::new(exe);
    cmd.args([
        "-m",
        &model.to_string_lossy(),
        "--host",
        "127.0.0.1",
        "--port",
        &port.to_string(),
        "-c",
        "8192",
        "-ngl",
        "99",
        "--jinja",
    ])
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .stdin(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }

    let child = cmd.spawn().expect("failed to spawn llama-server.exe");
    let mut guard = ServerGuard { child, base_url };

    let client = LlmClient::new(guard.base_url.clone()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        if let Ok(Some(status)) = guard.child.try_wait() {
            panic!("llama-server exited early with {status}");
        }
        if client.health().await.unwrap_or(false) {
            return guard;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!("llama-server timed out waiting for /health");
}

fn create_real_blend_file(blender_exe: &Path, out_blend: &Path) {
    let out_str = out_blend.to_string_lossy().replace('\\', "/");
    let py = format!(
        "import bpy; \
         mat = bpy.data.materials.new(name='PaintedSteel'); \
         bpy.ops.mesh.primitive_monkey_add(size=2.0, location=(0, 0, 1)); \
         suz = bpy.context.active_object; suz.name = 'HeroSuzanne'; \
         suz.data.materials.append(mat); \
         bpy.ops.wm.save_as_mainfile(filepath=r'{out_str}')"
    );
    let mut cmd = Command::new(blender_exe);
    cmd.args(["-b", "--factory-startup", "--python-expr", &py])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let status = cmd.status().expect("failed to run blender");
    assert!(status.success(), "blender save failed: {status}");
    assert!(out_blend.exists(), "blend file not created");
}

#[test]
#[ignore = "requires local Blender installation"]
fn live_blender_real_metadata_and_render() {
    let blender = find_blender_executable("").expect("Blender not found on machine");
    println!("Found Blender: {}", blender.display());

    let tmp = TempDir::new().unwrap();
    let blend_path = tmp.path().join("demo_scene.blend");
    create_real_blend_file(&blender, &blend_path);
    let size = fs::metadata(&blend_path).unwrap().len();
    println!("Created real .blend: {} bytes", size);

    // Inspect raw header bytes for debugging Blender 5.x format
    let raw_bytes = fs::read(&blend_path).unwrap();
    let header_preview: String = raw_bytes
        .iter()
        .take(24)
        .map(|b| if b.is_ascii_graphic() { *b as char } else { '.' })
        .collect();
    println!("Raw magic/header bytes (first 24): {:02x?} ({})", &raw_bytes[..raw_bytes.len().min(24)], header_preview);

    let meta = parse_blend_metadata(&blend_path).expect("parse_blend_metadata failed");
    println!("Parsed .blend metadata: {meta:#?}");
    assert!(!meta.block_counts.is_empty(), "expected non-empty block counts");
    assert!(
        meta.objects.iter().any(|o| o == "HeroSuzanne"),
        "expected HeroSuzanne object in Blender 5.2 file, got {:?}",
        meta.objects
    );
    assert!(
        meta.materials.iter().any(|m| m == "PaintedSteel"),
        "expected PaintedSteel material in Blender 5.2 file, got {:?}",
        meta.materials
    );

    let thumb_out = tmp.path().join("thumb.png");
    let thumb = extract_blend_thumbnail(&blend_path, &thumb_out).expect("extract thumb failed");
    println!("Embedded TEST thumbnail: {thumb:?}");

    let previews_dir = tmp.path().join("previews");
    let t0 = Instant::now();
    let preview = generate_blend_preview(&blend_path, "demo_scene.blend", &previews_dir, "", true)
        .expect("generate_blend_preview failed");
    println!(
        "Preview result ({:.2}s): source={}, path={:?}, note={}",
        t0.elapsed().as_secs_f32(),
        preview.source,
        preview.preview_path,
        preview.note
    );
    assert_eq!(preview.source, "blender_render");
    let png = preview.preview_path.unwrap();
    let png_size = fs::metadata(&png).unwrap().len();
    println!("Rendered PNG size: {} bytes", png_size);
    assert!(png_size > 1000, "rendered PNG looks empty");
}

#[tokio::test]
#[ignore = "requires local target/debug llama-server.exe and MiniCPM5-2B-Q4_K_M.gguf"]
async fn live_minicpm_explore_end_to_end() {
    let (exe, model) = find_local_llama().expect("local llama-server or MiniCPM model not found");
    println!("Starting llama-server: {}", exe.display());
    println!("Model: {}", model.display());
    let t_boot = Instant::now();
    let server = start_llama_server(&exe, &model).await;
    println!("llama-server ready at {} in {:.2}s", server.base_url, t_boot.elapsed().as_secs_f32());

    let client = LlmClient::new(server.base_url.clone()).unwrap();
    let tmp = TempDir::new().unwrap();
    let home = Home::from_root(tmp.path().join("home"));
    home.ensure_layout().unwrap();

    // --- Scenario A: C++ repo with real CodeGraph ---
    let cpp_dir = tmp.path().join("mini-renderer");
    fs::create_dir_all(cpp_dir.join(".git")).unwrap();
    fs::create_dir_all(cpp_dir.join("src")).unwrap();
    fs::write(
        cpp_dir.join("CMakeLists.txt"),
        "cmake_minimum_required(VERSION 3.20)\nproject(mini_renderer)\nadd_executable(renderer src/main.cpp src/shader.cpp)\n",
    )
    .unwrap();
    fs::write(
        cpp_dir.join("README.md"),
        "# Mini Renderer\n\nA lightweight C++20 software/Vulkan renderer demo for loading meshes and compiling PBR shaders.\n",
    )
    .unwrap();
    fs::write(
        cpp_dir.join("src/shader.h"),
        "#pragma once\n#include <string>\nclass ShaderProgram {\npublic:\n  bool compile(const std::string& path);\n  void bind();\n};\n",
    )
    .unwrap();
    fs::write(
        cpp_dir.join("src/shader.cpp"),
        "#include \"shader.h\"\nbool ShaderProgram::compile(const std::string& path) { return !path.empty(); }\nvoid ShaderProgram::bind() {}\n",
    )
    .unwrap();
    fs::write(
        cpp_dir.join("src/main.cpp"),
        "#include \"shader.h\"\nint main() { ShaderProgram sp; sp.compile(\"pbr.glsl\"); sp.bind(); return 0; }\n",
    )
    .unwrap();

    let added_cpp = Registry::add_folder(&home, &cpp_dir, None, false).unwrap();
    let reg = Registry::load(&home).unwrap();
    let idx = IndexHandle::open(&home, false, "app").unwrap();
    contexta_core::index::sync::reconcile_repo(&idx, &reg, &added_cpp.repo.id, |_| {}).unwrap();
    let cpp_profile = profile_folder(&cpp_dir).unwrap();
    println!("\n=== Scenario A (C++ Repo, Native Guided) ===");
    println!("Profile: kind={}, tags={:?}", cpp_profile.primary_kind.as_str(), cpp_profile.tags);

    let mut opts_a = ExploreRunnerOptions::for_local(8192);
    opts_a.tool_call_mode = ToolCallMode::Native;
    let ctx_cpp = ExploreContext {
        home: &home,
        repo_id: &added_cpp.repo.id,
        root: &cpp_dir,
        profile: &cpp_profile,
        index: Some(idx.clone()),
        llm: Some(&client),
        vision_client: None,
        blender_path: String::new(),
        doc_author: "minicpm",
        opts: opts_a,
    };

    let t_a = Instant::now();
    let out_a = EmbeddedExploreBackend
        .explore(&ctx_cpp, &|stage, msg| println!("  [{stage}] {msg}"))
        .await
        .expect("explore C++ failed");
    println!(
        "Scenario A done in {:.2}s: steps={}, fallback_synthesis={}, docs={}",
        t_a.elapsed().as_secs_f32(),
        out_a.steps_taken,
        out_a.fallback_synthesis,
        out_a.plan.docs.len()
    );
    for d in &out_a.plan.docs {
        let preview: String = d.content.chars().take(180).collect();
        println!("  - {} ({}) refs={:?}\n    {}", d.filename, d.title, d.code_refs, preview.replace('\n', " "));
    }
    let written_a = apply_explore_plan(&home, &reg, &added_cpp.repo.id, &out_a.plan, "minicpm").unwrap();
    println!("Written URIs: {written_a:?}");
    assert!(!written_a.is_empty());

    // --- Scenario B: Mixed Docs + Real Blender 5.2 folder ---
    if let Some(blender) = find_blender_executable("") {
        let mixed_dir = tmp.path().join("scene-pack");
        fs::create_dir_all(&mixed_dir).unwrap();
        fs::write(
            mixed_dir.join("art-direction.md"),
            "# 场景美术方向\n\n赛博朋克工业风，主材质为做旧喷漆钢（PaintedSteel）与潮湿混凝土。\n",
        )
        .unwrap();
        fs::write(
            mixed_dir.join("asset-notes.md"),
            "# 资产清单\n\n- HeroSuzanne: 主角猴头测试模型\n- PaintedSteel: 喷漆钢材质\n",
        )
        .unwrap();
        create_real_blend_file(&blender, &mixed_dir.join("hero_scene.blend"));

        let added_mix = Registry::add_folder(&home, &mixed_dir, None, false).unwrap();
        let reg2 = Registry::load(&home).unwrap();
        let mix_profile = profile_folder(&mixed_dir).unwrap();
        println!("\n=== Scenario B (Mixed Docs + Real Blender 5.2, Native Tool Calling Test) ===");
        println!("Profile: kind={}, tags={:?}", mix_profile.primary_kind.as_str(), mix_profile.tags);

        let mut opts_native = ExploreRunnerOptions::for_local(8192);
        opts_native.tool_call_mode = ToolCallMode::Native;
        let ctx_mix = ExploreContext {
            home: &home,
            repo_id: &added_mix.repo.id,
            root: &mixed_dir,
            profile: &mix_profile,
            index: None,
            llm: Some(&client),
            vision_client: None,
            blender_path: String::new(),
            doc_author: "minicpm",
            opts: opts_native,
        };
        let t_b = Instant::now();
        let out_b = EmbeddedExploreBackend
            .explore(&ctx_mix, &|stage, msg| println!("  [{stage}] {msg}"))
            .await
            .expect("explore mixed failed");
        println!(
            "Scenario B done in {:.2}s: steps={}, fallback_synthesis={}, docs={}",
            t_b.elapsed().as_secs_f32(),
            out_b.steps_taken,
            out_b.fallback_synthesis,
            out_b.plan.docs.len()
        );
        for d in &out_b.plan.docs {
            let preview: String = d.content.chars().take(180).collect();
            println!("  - {} ({})\n    {}", d.filename, d.title, preview.replace('\n', " "));
        }
        let written_b = apply_explore_plan(&home, &reg2, &added_mix.repo.id, &out_b.plan, "minicpm").unwrap();
        println!("Written URIs: {written_b:?}");
        assert!(!written_b.is_empty());
    }
}
