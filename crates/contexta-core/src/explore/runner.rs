use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::Result;
use crate::explore::plan::{
    load_explore_state, save_explore_state, ExploreDocDraft, ExplorePlan, ExploreState,
    MAX_DYNAMIC_DOCS,
};
use crate::explore::profile::{FolderKind, FolderProfile};
use crate::explore::tools::{build_tools_for_profile, truncate_output, ExploreTool, ToolEnv};
use crate::index::IndexHandle;
use crate::llm::{
    parse_json_tolerant, AgentMessage, ChatOptions, LlmClient, ToolCallMode, ToolDef,
};
use crate::paths::Home;

#[derive(Debug, Clone)]
pub struct ExploreRunnerOptions {
    pub max_steps: usize,
    pub output_char_limit: usize,
    pub ctx_size: u32,
    pub tool_call_mode: ToolCallMode,
    /// When true (local small models), Rust pre-collects key facts (CodeGraph overview,
    /// top doc TOCs, top .blend metadata/preview) before starting the limited loop.
    pub guided_mode: bool,
}

impl ExploreRunnerOptions {
    pub fn for_cloud(ctx_size: u32) -> Self {
        Self {
            max_steps: 16,
            output_char_limit: 6000,
            ctx_size: ctx_size.max(8192),
            tool_call_mode: ToolCallMode::Native,
            guided_mode: false,
        }
    }

    pub fn for_local(ctx_size: u32) -> Self {
        Self {
            max_steps: 6,
            output_char_limit: 1800,
            ctx_size: ctx_size.max(4096),
            tool_call_mode: ToolCallMode::Native,
            guided_mode: true,
        }
    }
}

pub struct ExploreContext<'a> {
    pub home: &'a Home,
    pub repo_id: &'a str,
    pub root: &'a Path,
    pub profile: &'a FolderProfile,
    pub index: Option<Arc<IndexHandle>>,
    pub llm: Option<&'a LlmClient>,
    pub vision_client: Option<LlmClient>,
    pub blender_path: String,
    pub doc_author: &'a str,
    pub opts: ExploreRunnerOptions,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExploreEvent {
    pub repo_id: String,
    pub phase: String, // "profiling" | "indexing" | "exploring" | "visualizing" | "synthesizing" | "writing" | "done" | "error"
    /// "stage" | "thought" | "tool_call" | "tool_result" | "plan" | "done" | "error"
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_steps: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    pub timestamp: String,
}

impl ExploreEvent {
    pub fn new(
        repo_id: &str,
        phase: &str,
        kind: &str,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            repo_id: repo_id.to_string(),
            phase: phase.to_string(),
            kind: kind.to_string(),
            step: None,
            max_steps: None,
            tool_name: None,
            title: title.into(),
            detail: detail.into(),
            timestamp: crate::doc::now_rfc3339(),
        }
    }

    pub fn with_step(mut self, step: usize, max_steps: usize) -> Self {
        self.step = Some(step);
        self.max_steps = Some(max_steps);
        self
    }

    pub fn with_tool(mut self, tool_name: impl Into<String>) -> Self {
        self.tool_name = Some(tool_name.into());
        self
    }
}

#[derive(Debug, Clone)]
pub struct ExploreOutput {
    pub plan: ExplorePlan,
    pub observations: Vec<String>,
    pub steps_taken: usize,
    pub llm_used: bool,
    pub fallback_synthesis: bool,
}

#[async_trait]
pub trait ExploreBackend: Send + Sync {
    fn name(&self) -> &'static str;
    async fn explore(
        &self,
        ctx: &ExploreContext<'_>,
        progress: &(dyn for<'p1, 'p2> Fn(&'p1 str, &'p2 str) + Send + Sync),
    ) -> Result<ExploreOutput>;

    async fn explore_with_events(
        &self,
        ctx: &ExploreContext<'_>,
        progress: &(dyn for<'p1, 'p2> Fn(&'p1 str, &'p2 str) + Send + Sync),
        _on_event: &(dyn for<'e> Fn(&'e ExploreEvent) + Send + Sync),
    ) -> Result<ExploreOutput> {
        self.explore(ctx, progress).await
    }
}

pub struct EmbeddedExploreBackend;

#[async_trait]
impl ExploreBackend for EmbeddedExploreBackend {
    fn name(&self) -> &'static str {
        "embedded"
    }

    async fn explore(
        &self,
        ctx: &ExploreContext<'_>,
        progress: &(dyn for<'p1, 'p2> Fn(&'p1 str, &'p2 str) + Send + Sync),
    ) -> Result<ExploreOutput> {
        self.explore_with_events(ctx, progress, &|_| {}).await
    }

    async fn explore_with_events(
        &self,
        ctx: &ExploreContext<'_>,
        progress: &(dyn for<'p1, 'p2> Fn(&'p1 str, &'p2 str) + Send + Sync),
        on_event: &(dyn for<'e> Fn(&'e ExploreEvent) + Send + Sync),
    ) -> Result<ExploreOutput> {
        let mut state = match load_explore_state(ctx.home, ctx.repo_id) {
            Some(prev) if prev.profile_hash == ctx.profile.profile_hash => prev,
            _ => ExploreState {
                phase: "exploring".to_string(),
                profile_hash: ctx.profile.profile_hash.clone(),
                ..Default::default()
            },
        };
        state.phase = "exploring".to_string();

        let env = ToolEnv::new(
            ctx.repo_id.to_string(),
            ctx.root.to_path_buf(),
            ctx.home.clone(),
            ctx.index.clone(),
            ctx.vision_client.clone(),
            ctx.blender_path.clone(),
            ctx.opts.output_char_limit,
        );
        // Restore cached visual descriptions from prior interrupted runs
        if !state.visual_cache.is_empty() {
            let mut vc = env.visual_cache.lock().unwrap();
            for (k, v) in &state.visual_cache {
                vc.insert(k.clone(), v.clone());
            }
        }

        let tools = build_tools_for_profile(ctx.profile, ctx.index.is_some());
        let tool_defs: Vec<ToolDef> = tools.iter().map(|t| t.def()).collect();
        let tool_map: HashMap<String, &dyn ExploreTool> = tools
            .iter()
            .map(|t| (t.def().name, t.as_ref()))
            .collect();

        // Phase 1a: Deterministic pre-collection (always helpful for 3D/code overview & essential for 2B guided mode)
        let mut observations = state.observations.clone();
        if observations.is_empty() {
            progress("exploring", "正在采集文件夹关键线索...");
            on_event(&ExploreEvent::new(
                ctx.repo_id,
                "exploring",
                "stage",
                "预采集确定性线索",
                "先扫描目录入口、CodeGraph 概览、重点文档大纲与 3D 资产元数据，为后续自主探索提供锚点。",
            ));
            let seed_obs = collect_initial_observations(ctx, &env, &tool_map, progress, on_event).await;
            observations.extend(seed_obs);
            state.observations = observations.clone();
            state.visual_cache = env.visual_cache.lock().unwrap().clone();
            let _ = save_explore_state(ctx.home, ctx.repo_id, &mut state);
        }

        let mut steps_taken = 0usize;
        let mut notes_from_agent = String::new();
        let llm_used = ctx.llm.is_some();

        // Phase 1b: Multi-turn read-only explore loop
        if let Some(llm) = ctx.llm {
            let sys_prompt = build_explore_system_prompt(ctx.profile, ctx.opts.guided_mode);
            let mut initial_user = format!(
                "请探索以下本地文件夹并收集生成知识文档所需的事实：\n\n{}",
                ctx.profile.to_prompt_summary()
            );
            if !observations.is_empty() {
                initial_user.push_str("\n\n=== 已预采集的确定性观察 ===\n");
                for obs in &observations {
                    initial_user.push_str(obs);
                    initial_user.push_str("\n\n");
                }
            }
            if ctx.opts.guided_mode {
                initial_user.push_str(
                    "\n说明：当前为引导模式。如果以上线索仍缺少关键细节，可再调用 1-3 次工具补充；否则直接给出简短发现总结。",
                );
            } else {
                initial_user.push_str(
                    "\n请自主调用工具深入查看核心结构、代码符号/关系、文档大纲或 3D/视觉内容。收集充分后请直接输出你的探索笔记总结。",
                );
            }

            let mut history = vec![
                AgentMessage::system(sys_prompt),
                AgentMessage::user(initial_user),
            ];
            let mut seen_calls: HashSet<String> = HashSet::new();
            let mut invalid_streak = 0usize;
            let mut active_mode = ctx.opts.tool_call_mode;

            // Context soft cap: 70% of ctx_size * 2 chars/token approximation
            let soft_char_budget = ((ctx.opts.ctx_size as f32) * 0.70 * 2.0) as usize;

            for step in 1..=ctx.opts.max_steps {
                steps_taken = step;
                progress(
                    "exploring",
                    &format!("正在探索第 {step}/{} 步...", ctx.opts.max_steps),
                );
                compact_history_if_needed(&mut history, soft_char_budget);

                let turn = llm
                    .chat_with_tools(
                        &history,
                        &tool_defs,
                        active_mode,
                        &ChatOptions {
                            temperature: 0.2,
                            max_tokens: if ctx.opts.guided_mode { 512 } else { 1024 },
                            ctx_size: ctx.opts.ctx_size,
                            timeout_secs: 120,
                            ..Default::default()
                        },
                    )
                    .await;

                let turn = match turn {
                    Ok(t) => {
                        active_mode = t.mode_used;
                        t
                    }
                    Err(e) => {
                        tracing::warn!("Explore loop step {step} failed: {e}");
                        on_event(
                            &ExploreEvent::new(
                                ctx.repo_id,
                                "exploring",
                                "error",
                                format!("第 {step} 步模型调用失败"),
                                e.to_string(),
                            )
                            .with_step(step, ctx.opts.max_steps),
                        );
                        invalid_streak += 1;
                        if invalid_streak >= 2 {
                            break;
                        }
                        continue;
                    }
                };

                // Emit model's reasoning / thought text so users can see what the agent is thinking
                let thought_parts: Vec<&str> = [
                    turn.reasoning.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                    (!turn.content.trim().is_empty()).then_some(turn.content.trim()),
                ]
                .into_iter()
                .flatten()
                .collect();
                if !thought_parts.is_empty() {
                    let thought_text = truncate_output(&thought_parts.join("\n\n"), 2000);
                    let title = if turn.tool_calls.is_empty() {
                        format!("第 {step} 步 · 完成探索并汇总观察")
                    } else {
                        format!("第 {step} 步 · 思考")
                    };
                    on_event(
                        &ExploreEvent::new(ctx.repo_id, "exploring", "thought", title, thought_text)
                            .with_step(step, ctx.opts.max_steps),
                    );
                }

                if turn.tool_calls.is_empty() {
                    if !turn.content.trim().is_empty() {
                        notes_from_agent = turn.content.clone();
                    }
                    break;
                }

                history.push(AgentMessage::assistant_tool_calls(
                    Some(turn.content.clone()),
                    &turn.tool_calls,
                ));

                let mut executed_any = false;
                for call in &turn.tool_calls {
                    let sig = format!(
                        "{}:{}",
                        call.name,
                        serde_json::to_string(&call.arguments).unwrap_or_default()
                    );
                    if !seen_calls.insert(sig) {
                        history.push(AgentMessage::tool_result(
                            &call.id,
                            "已执行过相同的工具调用，请换一个目标或直接汇总发现。",
                        ));
                        continue;
                    }

                    progress(
                        "exploring",
                        &format!(
                            "正在探索第 {step}/{} 步：{}",
                            ctx.opts.max_steps, call.name
                        ),
                    );
                    let args_pretty = serde_json::to_string(&call.arguments).unwrap_or_default();
                    on_event(
                        &ExploreEvent::new(
                            ctx.repo_id,
                            "exploring",
                            "tool_call",
                            format!("调用工具 {}", call.name),
                            args_pretty,
                        )
                        .with_step(step, ctx.opts.max_steps)
                        .with_tool(&call.name),
                    );
                    let result_text = match tool_map.get(&call.name) {
                        Some(tool) => match tool.execute(&env, call.arguments.clone()).await {
                            Ok(s) => {
                                executed_any = true;
                                s
                            }
                            Err(e) => format!("工具 '{}' 执行失败: {e}", call.name),
                        },
                        None => format!("未知工具 '{}'，请从给定工具列表中选择。", call.name),
                    };

                    let clipped = truncate_output(&result_text, ctx.opts.output_char_limit);
                    on_event(
                        &ExploreEvent::new(
                            ctx.repo_id,
                            "exploring",
                            "tool_result",
                            format!("{} 返回结果", call.name),
                            truncate_output(&clipped, 1500),
                        )
                        .with_step(step, ctx.opts.max_steps)
                        .with_tool(&call.name),
                    );
                    observations.push(format!("[{}] {}", call.name, clipped));
                    history.push(AgentMessage::tool_result(&call.id, clipped));
                }

                if executed_any {
                    invalid_streak = 0;
                    state.observations = observations.clone();
                    state.visual_cache = env.visual_cache.lock().unwrap().clone();
                    let _ = save_explore_state(ctx.home, ctx.repo_id, &mut state);
                } else {
                    invalid_streak += 1;
                    if invalid_streak >= 2 {
                        break;
                    }
                }
            }
        }

        // Phase 2: Dynamic document plan synthesis
        state.phase = "synthesizing".to_string();
        let _ = save_explore_state(ctx.home, ctx.repo_id, &mut state);
        progress("synthesizing", "正在规划并生成知识文档草稿...");
        on_event(&ExploreEvent::new(
            ctx.repo_id,
            "synthesizing",
            "stage",
            "规划并生成知识文档草稿",
            if ctx.llm.is_some() {
                "正在汇总已采集线索与探索笔记，由模型动态规划文档结构与正文。"
            } else {
                "模型未启动，正在根据确定性扫描结果生成基础草稿文档。"
            },
        ));

        let (plan, fallback_synthesis) = if let Some(llm) = ctx.llm {
            match synthesize_plan(ctx, llm, &observations, &notes_from_agent).await {
                Some(p) if !p.docs.is_empty() => (p, false),
                _ => (build_deterministic_fallback_plan(ctx, &observations), true),
            }
        } else {
            (build_deterministic_fallback_plan(ctx, &observations), true)
        };

        let plan_summary = plan
            .docs
            .iter()
            .map(|d| format!("- {}（{}）", d.filename, d.title))
            .collect::<Vec<_>>()
            .join("\n");
        on_event(&ExploreEvent::new(
            ctx.repo_id,
            "synthesizing",
            "plan",
            if fallback_synthesis {
                format!("已生成确定性兜底规划（{} 篇）", plan.docs.len())
            } else {
                format!("已完成文档规划（{} 篇）", plan.docs.len())
            },
            plan_summary,
        ));

        state.phase = "done".to_string();
        state.observations = observations.clone();
        state.visual_cache = env.visual_cache.lock().unwrap().clone();
        state.planned_docs = plan.docs.iter().map(|d| d.filename.clone()).collect();
        let _ = save_explore_state(ctx.home, ctx.repo_id, &mut state);

        Ok(ExploreOutput {
            plan,
            observations,
            steps_taken,
            llm_used,
            fallback_synthesis,
        })
    }
}

async fn collect_initial_observations(
    ctx: &ExploreContext<'_>,
    env: &ToolEnv,
    tool_map: &HashMap<String, &dyn ExploreTool>,
    progress: &(dyn Fn(&str, &str) + Send + Sync),
    on_event: &(dyn Fn(&ExploreEvent) + Send + Sync),
) -> Vec<String> {
    let mut obs = Vec::new();

    // 1. CodeGraph overview when available
    if ctx.profile.has_code() && ctx.index.is_some() {
        if let Some(tool) = tool_map.get("code_overview") {
            if let Ok(text) = tool.execute(env, json!({ "top_n": 15 })).await {
                on_event(
                    &ExploreEvent::new(
                        ctx.repo_id,
                        "exploring",
                        "tool_result",
                        "预采集 · CodeGraph 总览",
                        truncate_output(&text, 1200),
                    )
                    .with_tool("code_overview"),
                );
                obs.push(format!("[code_overview] {text}"));
            }
        }
    }

    // 2. README excerpt when present
    if let Some(ref cf) = ctx.profile.code_facts {
        if let Some(ref readme) = cf.readme_excerpt {
            let clipped: String = readme.chars().take(1500).collect();
            on_event(
                &ExploreEvent::new(
                    ctx.repo_id,
                    "exploring",
                    "tool_result",
                    "预采集 · README 摘要",
                    truncate_output(&clipped, 800),
                )
                .with_tool("read_file"),
            );
            obs.push(format!("[README] {clipped}"));
        }
    }

    // 3. Top notable documents (only in guided mode or for docs/mixed folders)
    let doc_limit = if ctx.opts.guided_mode { 3 } else { 2 };
    if let Some(doc_tool) = tool_map.get("doc_inspect") {
        let mut count = 0;
        for f in &ctx.profile.notable_files {
            if count >= doc_limit {
                break;
            }
            if f.category == "docs" && f.reason != "README" {
                if let Ok(info) = doc_tool.execute(env, json!({ "path": f.path })).await {
                    on_event(
                        &ExploreEvent::new(
                            ctx.repo_id,
                            "exploring",
                            "tool_result",
                            format!("预采集 · 文档大纲 {}", f.path),
                            truncate_output(&info, 1000),
                        )
                        .with_tool("doc_inspect"),
                    );
                    obs.push(format!("[doc_inspect:{}] {info}", f.path));
                    count += 1;
                }
            }
        }
    }

    // 4. Top 3D assets (.blend / .glb / .gltf) + preview & visual analysis
    if let Some(inspect_3d) = tool_map.get("inspect_3d_asset") {
        let mut count = 0;
        for f in &ctx.profile.notable_files {
            if count >= 2 {
                break;
            }
            if f.category == "creative_3d" {
                progress("visualizing", &format!("正在分析 3D 资产: {}", f.path));
                on_event(
                    &ExploreEvent::new(
                        ctx.repo_id,
                        "visualizing",
                        "tool_call",
                        format!("分析 3D 资产 {}", f.path),
                        "解析内部场景/对象/材质结构并尝试生成预览图。",
                    )
                    .with_tool("inspect_3d_asset"),
                );
                if let Ok(info) = inspect_3d.execute(env, json!({ "path": f.path })).await {
                    on_event(
                        &ExploreEvent::new(
                            ctx.repo_id,
                            "visualizing",
                            "tool_result",
                            format!("{} 结构解析完成", f.path),
                            truncate_output(&info, 1200),
                        )
                        .with_tool("inspect_3d_asset"),
                    );
                    obs.push(format!("[inspect_3d_asset:{}] {info}", f.path));
                }
                if f.path.to_ascii_lowercase().ends_with(".blend") {
                    if let Some(render_tool) = tool_map.get("render_blend_preview") {
                        if let Ok(render_msg) = render_tool
                            .execute(env, json!({ "path": f.path, "high_res": true }))
                            .await
                        {
                            on_event(
                                &ExploreEvent::new(
                                    ctx.repo_id,
                                    "visualizing",
                                    "tool_result",
                                    format!("{} 预览图状态", f.path),
                                    truncate_output(&render_msg, 600),
                                )
                                .with_tool("render_blend_preview"),
                            );
                            obs.push(format!("[render_blend_preview:{}] {render_msg}", f.path));
                            // If a preview PNG path was emitted and vision client is available, describe it once
                            if env.vision_client.is_some() {
                                if let Some(png_path) = extract_preview_path(&render_msg) {
                                    if let Some(vis_tool) = tool_map.get("describe_visual") {
                                        if let Ok(desc) = vis_tool
                                            .execute(
                                                env,
                                                json!({ "path": png_path, "question": "描述该 3D 场景预览图的主体对象、空间布局、风格与材质特点。" }),
                                            )
                                            .await
                                        {
                                            on_event(
                                                &ExploreEvent::new(
                                                    ctx.repo_id,
                                                    "visualizing",
                                                    "tool_result",
                                                    format!("{} 视觉描述", f.path),
                                                    truncate_output(&desc, 1000),
                                                )
                                                .with_tool("describe_visual"),
                                            );
                                            obs.push(format!("[describe_visual:{}] {desc}", f.path));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                count += 1;
            }
        }
    }

    // 5. Representative images for media-only folders
    if !ctx.profile.has_3d() && ctx.profile.has_media() && env.vision_client.is_some() {
        if let Some(vis_tool) = tool_map.get("describe_visual") {
            let mut count = 0;
            for f in &ctx.profile.notable_files {
                if count >= 2 {
                    break;
                }
                if f.category == "media" && f.reason == "代表性图片" {
                    progress("visualizing", &format!("正在识别图片内容: {}", f.path));
                    if let Ok(desc) = vis_tool.execute(env, json!({ "path": f.path })).await {
                        on_event(
                            &ExploreEvent::new(
                                ctx.repo_id,
                                "visualizing",
                                "tool_result",
                                format!("图片识别 · {}", f.path),
                                truncate_output(&desc, 1000),
                            )
                            .with_tool("describe_visual"),
                        );
                        obs.push(format!("[describe_visual:{}] {desc}", f.path));
                        count += 1;
                    }
                }
            }
        }
    }

    obs
}

fn extract_preview_path(msg: &str) -> Option<String> {
    let first_line = msg.lines().next()?;
    let (_, path) = first_line.split_once(": ")?;
    let p = path.trim();
    if !p.is_empty() && Path::new(p).exists() {
        Some(p.to_string())
    } else {
        None
    }
}

fn build_explore_system_prompt(profile: &FolderProfile, guided: bool) -> String {
    let mode_hint = if guided {
        "当前运行于引导模式，工具调用次数有限，请优先做最关键的 1-2 次补充查看后迅速总结。"
    } else {
        "请善用 CodeGraph / 文档探针 / 3D 与视觉工具，先看全局再按需深读关键文件。"
    };
    format!(
        "你是 Contexta 的只读文件夹探索 Agent。\n\
         你的任务是侦察「{}」（主类型: {}），为人类和其他 AI Agent 收集准确的事实线索。\n\
         原则：\n\
         1. 严格只读，绝不编造未读到的文件、符号或画面内容。\n\
         2. {mode_hint}\n\
         3. 收集完毕后，直接输出精炼的中文观察笔记（涵盖核心内容、结构模块、重要文件/符号/资产、视觉特征与潜在关系）。",
        profile.name,
        profile.primary_kind.as_str()
    )
}

fn compact_history_if_needed(history: &mut Vec<AgentMessage>, soft_char_budget: usize) {
    let total: usize = history.iter().map(|m| m.char_len()).sum();
    if total <= soft_char_budget {
        return;
    }
    // Truncate older tool result messages (keeping system[0], user[1], and latest 4 messages intact)
    let protected_tail = 4usize;
    if history.len() <= 2 + protected_tail {
        return;
    }
    let end = history.len() - protected_tail;
    for msg in &mut history[2..end] {
        if msg.role == "tool" {
            if let Some(ref c) = msg.content {
                let text = c.as_text();
                if text.chars().count() > 240 {
                    let head: String = text.chars().take(200).collect();
                    msg.content = Some(crate::llm::MessageContent::Text(format!(
                        "{head}\n…[已压缩旧工具输出]"
                    )));
                }
            }
        }
    }
}

async fn synthesize_plan(
    ctx: &ExploreContext<'_>,
    llm: &LlmClient,
    observations: &[String],
    agent_notes: &str,
) -> Option<ExplorePlan> {
    let obs_budget = if ctx.opts.guided_mode { 5000 } else { 18000 };
    let mut obs_text = String::new();
    for o in observations {
        if obs_text.chars().count() + o.chars().count() > obs_budget {
            break;
        }
        obs_text.push_str(o);
        obs_text.push_str("\n\n");
    }

    let doc_guidance = if ctx.profile.primary_kind == FolderKind::Code {
        "这是代码仓库。请产出标准骨架文档（repo.md、structure.md、tech-stack.md、features.md），如规模较大可额外补充 1 篇专题文档（如 architecture.md）。请在相关文档的 `code_refs` 数组里填入真实存在的相对文件路径或符号（如 `src/main.rs`）。"
    } else {
        "这是非代码或混合文件夹。必须包含 1 篇入口总览 `overview.md`，其余文档请按实际内容动态规划 1~5 篇（如 `scene-and-assets.md`、`document-index.md`、`code-architecture.md`、`media-catalog.md` 等），避免套用无意义的 tech-stack.md。"
    };

    let sys = "你是 Contexta 知识库文档综合器。请严格输出一个 JSON 对象，不要包含解释性前后缀。格式：\n\
               {\"overview_summary\":\"一句话总览\",\"docs\":[{\"filename\":\"overview.md\",\"title\":\"标题\",\"kind\":\"overview\",\"summary\":\"一句话摘要\",\"code_refs\":[],\"content\":\"Markdown 正文\"}]}\n\
               约束：docs 数量 1~6 篇；filename 只能是单层文件名且以 .md 结尾；content 只基于观察事实，未知处写“待补充”。";

    let user = format!(
        "{doc_guidance}\n\n## 文件夹画像\n{}\n\n## 探索观察\n{obs_text}\n\n## Agent 笔记\n{}",
        ctx.profile.to_prompt_summary(),
        if agent_notes.trim().is_empty() {
            "（无额外笔记）"
        } else {
            agent_notes
        }
    );

    let reply = llm
        .simple_chat(
            sys,
            &user,
            &ChatOptions {
                temperature: 0.2,
                max_tokens: if ctx.opts.guided_mode { 1800 } else { 4096 },
                ctx_size: ctx.opts.ctx_size,
                timeout_secs: 180,
                ..Default::default()
            },
        )
        .await
        .ok()?;

    let val: Value = parse_json_tolerant(&reply)?;
    let mut plan: ExplorePlan = serde_json::from_value(val).ok()?;
    plan.docs.truncate(MAX_DYNAMIC_DOCS);
    if plan.docs.is_empty() {
        return None;
    }
    Some(plan)
}

/// Deterministic fallback plan so even when LLM is offline/fails, users still get clean draft docs.
pub fn build_deterministic_fallback_plan(
    ctx: &ExploreContext<'_>,
    observations: &[String],
) -> ExplorePlan {
    let p = ctx.profile;
    let mut docs = Vec::new();
    let tree_text = p.top_tree.join("\n");

    let obs_md = if observations.is_empty() {
        String::new()
    } else {
        let mut s = String::from("\n## 已采集线索\n\n");
        for o in observations.iter().take(10) {
            let clipped: String = o.chars().take(800).collect();
            s.push_str(&format!("{clipped}\n\n"));
        }
        s
    };

    if p.primary_kind == FolderKind::Code {
        let langs = p
            .code_facts
            .as_ref()
            .map(|cf| {
                cf.languages
                    .iter()
                    .map(|(l, n)| format!("{l} ({n})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let remote_line = p
            .code_facts
            .as_ref()
            .and_then(|cf| cf.remote.as_deref())
            .map(|r| format!("- 远程地址：`{r}`\n"))
            .unwrap_or_default();
        let branch_line = p
            .code_facts
            .as_ref()
            .and_then(|cf| cf.branch.as_deref())
            .map(|b| format!("- 当前分支：`{b}`\n"))
            .unwrap_or_default();
        let code_refs: Vec<String> = p
            .notable_files
            .iter()
            .filter(|f| f.category == "code")
            .take(8)
            .map(|f| f.path.clone())
            .collect();

        docs.push(ExploreDocDraft {
            filename: "repo.md".to_string(),
            title: p.name.clone(),
            kind: "overview".to_string(),
            summary: format!("{} 代码仓库（自动画像草稿）", p.name),
            code_refs: code_refs.clone(),
            content: format!(
                "# {}\n\n## 定位\n\n待补充（当前为确定性扫描草稿，模型就绪后可重新生成）。\n\n## 基本信息\n\n{remote_line}{branch_line}- 主要语言：{langs}\n- 标签：{}\n{obs_md}",
                p.name,
                p.tags.join(", ")
            ),
        });
        docs.push(ExploreDocDraft {
            filename: "structure.md".to_string(),
            title: "目录结构".to_string(),
            kind: "structure".to_string(),
            summary: format!("{} 目录结构说明", p.name),
            code_refs,
            content: format!(
                "# 目录结构\n\n## 目录树\n\n```text\n{tree_text}\n```\n\n## 关键目录说明\n\n待补充。\n"
            ),
        });
        let mut tech_rows = String::from("| 技术 | 版本 | 用途 | 选择原因 |\n|---|---|---|---|\n");
        if let Some(ref cf) = p.code_facts {
            for (lang, _) in &cf.languages {
                tech_rows.push_str(&format!("| {lang} | - | 待补充 | 待补充 |\n"));
            }
            for m in &cf.manifests {
                for dep in m.deps.iter().take(10) {
                    tech_rows.push_str(&format!("| {dep} | - | 待补充 | 待补充 |\n"));
                }
            }
        }
        docs.push(ExploreDocDraft {
            filename: "tech-stack.md".to_string(),
            title: "技术栈".to_string(),
            kind: "tech-stack".to_string(),
            summary: format!("{} 技术栈", p.name),
            code_refs: Vec::new(),
            content: format!("# 技术栈\n\n{tech_rows}"),
        });
        docs.push(ExploreDocDraft {
            filename: "features.md".to_string(),
            title: "功能".to_string(),
            kind: "features".to_string(),
            summary: format!("{} 功能清单", p.name),
            code_refs: Vec::new(),
            content: "# 功能\n\n## 已实现\n\n- 待补充\n\n## 进行中\n\n## 计划中\n".to_string(),
        });
    } else {
        docs.push(ExploreDocDraft {
            filename: "overview.md".to_string(),
            title: p.name.clone(),
            kind: "overview".to_string(),
            summary: format!("{}（{} 文件夹）", p.name, p.primary_kind.as_str()),
            code_refs: Vec::new(),
            content: format!(
                "# {}\n\n## 总览\n\n{}\n\n## 目录结构\n\n```text\n{tree_text}\n```\n{obs_md}",
                p.name,
                p.to_prompt_summary()
            ),
        });

        let asset_notes: Vec<&String> = observations
            .iter()
            .filter(|o| {
                o.starts_with("[inspect_3d_asset")
                    || o.starts_with("[render_blend_preview")
                    || o.starts_with("[describe_visual")
            })
            .collect();
        if !asset_notes.is_empty() {
            let mut body = String::from("# 资产与视觉清单\n\n");
            for n in asset_notes {
                body.push_str(&format!("{n}\n\n"));
            }
            docs.push(ExploreDocDraft {
                filename: "assets-overview.md".to_string(),
                title: "资产与视觉清单".to_string(),
                kind: "assets".to_string(),
                summary: format!("{} 3D 与视觉资产清单", p.name),
                code_refs: Vec::new(),
                content: body,
            });
        }

        let doc_notes: Vec<&String> = observations
            .iter()
            .filter(|o| o.starts_with("[doc_inspect"))
            .collect();
        if !doc_notes.is_empty() {
            let mut body = String::from("# 文档索引\n\n");
            for n in doc_notes {
                body.push_str(&format!("{n}\n\n"));
            }
            docs.push(ExploreDocDraft {
                filename: "document-index.md".to_string(),
                title: "文档索引".to_string(),
                kind: "index".to_string(),
                summary: format!("{} 文档结构与大纲索引", p.name),
                code_refs: Vec::new(),
                content: body,
            });
        }
    }

    ExplorePlan {
        overview_summary: format!("{} ({})", p.name, p.primary_kind.as_str()),
        docs,
    }
}
