use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use async_trait::async_trait;
use quick_xml::events::Event;
use quick_xml::Reader;
use serde_json::{json, Value};
use zip::ZipArchive;

use crate::error::{CoreError, Result};
use crate::explore::tools::{truncate_output, ExploreTool, ToolEnv};
use crate::llm::ToolDef;

pub fn tools() -> Vec<Box<dyn ExploreTool>> {
    vec![Box::new(DocInspectTool), Box::new(DocReadSectionTool)]
}

struct DocInspectTool;

#[async_trait]
impl ExploreTool for DocInspectTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "doc_inspect".to_string(),
            description: "探查文档元信息与结构大纲（支持 .pdf/.docx/.pptx/.xlsx/.epub/.md/.txt），自动检测 PDF 是否为扫描件".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "相对文档路径" }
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
        let info = inspect_document(&path, rel)?;
        Ok(truncate_output(&info, env.output_char_limit))
    }
}

struct DocReadSectionTool;

#[async_trait]
impl ExploreTool for DocReadSectionTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "doc_read_section".to_string(),
            description: "渐进式读取文档指定页码范围（PDF）或字符偏移/章节（DOCX/PPTX/XLSX/EPUB/MD/TXT）并转为纯文本".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "相对文档路径" },
                    "start_page": { "type": "integer", "description": "PDF/PPTX 起始页码（1 起，默认 1）" },
                    "end_page": { "type": "integer", "description": "PDF/PPTX 结束页码（含，默认 start_page + 2）" },
                    "start_offset": { "type": "integer", "description": "文本/DOCX/EPUB 起始字符偏移，默认 0" },
                    "max_chars": { "type": "integer", "description": "最大返回字符数，默认 3000" }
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
        let start_page = args.get("start_page").and_then(|v| v.as_u64()).unwrap_or(1).max(1) as u32;
        let end_page = args
            .get("end_page")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32)
            .unwrap_or(start_page.saturating_add(2));
        let start_offset = args.get("start_offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let max_chars = args
            .get("max_chars")
            .and_then(|v| v.as_u64())
            .unwrap_or(3000)
            .clamp(200, env.output_char_limit as u64) as usize;

        let text = read_document_section(&path, rel, start_page, end_page, start_offset, max_chars)?;
        Ok(truncate_output(&text, env.output_char_limit))
    }
}

pub fn inspect_document(path: &Path, rel: &str) -> Result<String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => inspect_pdf(path, rel),
        "docx" => inspect_docx(path, rel),
        "pptx" => inspect_pptx(path, rel),
        "xlsx" => inspect_xlsx(path, rel),
        "epub" => inspect_epub(path, rel),
        "md" | "markdown" | "mdx" | "txt" | "rst" | "adoc" | "org" | "csv" => {
            inspect_plain_doc(path, rel)
        }
        _ => inspect_plain_doc(path, rel),
    }
}

pub fn read_document_section(
    path: &Path,
    rel: &str,
    start_page: u32,
    end_page: u32,
    start_offset: usize,
    max_chars: usize,
) -> Result<String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => read_pdf_pages(path, rel, start_page, end_page, max_chars),
        "docx" => {
            let text = extract_docx_text(path)?;
            Ok(slice_text_window(rel, &text, start_offset, max_chars))
        }
        "pptx" => read_pptx_slides(path, rel, start_page, end_page, max_chars),
        "xlsx" => {
            let text = extract_xlsx_preview(path, 80)?;
            Ok(slice_text_window(rel, &text, start_offset, max_chars))
        }
        "epub" => {
            let text = extract_epub_text(path)?;
            Ok(slice_text_window(rel, &text, start_offset, max_chars))
        }
        _ => {
            let bytes = fs::read(path)?;
            let text = String::from_utf8_lossy(&bytes).to_string();
            Ok(slice_text_window(rel, &text, start_offset, max_chars))
        }
    }
}

fn slice_text_window(rel: &str, text: &str, start_offset: usize, max_chars: usize) -> String {
    let total = text.chars().count();
    if start_offset >= total {
        return format!("文档 {rel} 共 {total} 字符，偏移 {start_offset} 超出范围。");
    }
    let slice: String = text.chars().skip(start_offset).take(max_chars).collect();
    let end = (start_offset + slice.chars().count()).min(total);
    format!(
        "=== {rel} (chars {start_offset}-{end} / {total}) ===\n{slice}"
    )
}

fn inspect_plain_doc(path: &Path, rel: &str) -> Result<String> {
    let bytes = fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines = text.lines().count();
    let chars = text.chars().count();
    let mut headings = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.starts_with('#') && t.chars().take_while(|c| *c == '#').count() <= 4 {
            let clipped: String = t.chars().take(120).collect();
            headings.push(format!("L{}: {clipped}", idx + 1));
            if headings.len() >= 40 {
                break;
            }
        }
    }
    let mut out = format!("文档: {rel}\n格式: 文本/Markdown\n行数: {lines}\n字符数: {chars}\n");
    if !headings.is_empty() {
        out.push_str(&format!("标题大纲:\n{}\n", headings.join("\n")));
    } else {
        let preview: String = text.chars().take(360).collect();
        out.push_str(&format!("开头摘要:\n{preview}\n"));
    }
    Ok(out)
}

fn inspect_pdf(path: &Path, rel: &str) -> Result<String> {
    let doc = lopdf::Document::load(path)
        .map_err(|e| CoreError::Internal(format!("解析 PDF '{rel}' 失败: {e}")))?;
    let pages = doc.get_pages();
    let page_count = pages.len();

    let mut out = format!("文档: {rel}\n格式: PDF\n页数: {page_count}\n");

    // Extract Title / Author from Info dictionary if available
    if let Ok(info_id) = doc.trailer.get(b"Info").and_then(|o| o.as_reference()) {
        if let Ok(info_dict) = doc.get_dictionary(info_id) {
            for (k, label) in [(b"Title".as_slice(), "标题"), (b"Author".as_slice(), "作者")] {
                if let Ok(val) = info_dict.get(k) {
                    if let Ok(bytes) = val.as_str() {
                        let s = decode_pdf_string(bytes);
                        if !s.trim().is_empty() {
                            out.push_str(&format!("{label}: {s}\n"));
                        }
                    }
                }
            }
        }
    }

    // Check first up to 5 pages to detect scanned PDFs
    let sample_pages: Vec<u32> = (1..=(page_count as u32).min(5)).collect();
    let sample_text = doc.extract_text(&sample_pages).unwrap_or_default();
    let non_ws_chars = sample_text.chars().filter(|c| !c.is_whitespace()).count();
    let is_scanned = page_count > 0 && non_ws_chars < 30;

    out.push_str(&format!(
        "是否疑似扫描件: {}\n",
        if is_scanned { "是（未检测到有效文本层，需视觉/OCR 识别）" } else { "否" }
    ));

    if !is_scanned && !sample_text.trim().is_empty() {
        let preview: String = sample_text.trim().chars().take(600).collect();
        out.push_str(&format!("首页文本预览:\n{preview}\n"));
    }

    Ok(out)
}

fn read_pdf_pages(
    path: &Path,
    rel: &str,
    start_page: u32,
    end_page: u32,
    max_chars: usize,
) -> Result<String> {
    let doc = lopdf::Document::load(path)
        .map_err(|e| CoreError::Internal(format!("解析 PDF '{rel}' 失败: {e}")))?;
    let total = doc.get_pages().len() as u32;
    if total == 0 {
        return Ok(format!("PDF '{rel}' 不包含页面。"));
    }
    let s = start_page.clamp(1, total);
    let e = end_page.clamp(s, total).min(s + 9);
    let nums: Vec<u32> = (s..=e).collect();
    let text = doc
        .extract_text(&nums)
        .unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(format!(
            "PDF '{rel}' 第 {s}-{e} 页无文本层（疑似纯图片/扫描件）。"
        ));
    }
    let clipped: String = text.chars().take(max_chars).collect();
    Ok(format!("=== {rel} (PDF pages {s}-{e} / {total}) ===\n{clipped}"))
}

fn decode_pdf_string(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        String::from_utf8_lossy(bytes).to_string()
    }
}

fn inspect_docx(path: &Path, rel: &str) -> Result<String> {
    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| CoreError::Internal(format!("打开 DOCX '{rel}' 失败: {e}")))?;
    let xml = read_zip_entry_string(&mut zip, "word/document.xml")?;
    let (paragraphs, headings) = parse_docx_paragraphs(&xml);
    let total_chars: usize = paragraphs.iter().map(|p| p.chars().count()).sum();
    let mut out = format!(
        "文档: {rel}\n格式: DOCX\n段落数: {}\n字符数: {total_chars}\n",
        paragraphs.len()
    );
    if !headings.is_empty() {
        out.push_str(&format!(
            "标题大纲:\n{}\n",
            headings.into_iter().take(40).collect::<Vec<_>>().join("\n")
        ));
    } else if let Some(first) = paragraphs.first() {
        let p: String = first.chars().take(400).collect();
        out.push_str(&format!("开头摘要:\n{p}\n"));
    }
    Ok(out)
}

fn extract_docx_text(path: &Path) -> Result<String> {
    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| CoreError::Internal(format!("打开 DOCX 失败: {e}")))?;
    let xml = read_zip_entry_string(&mut zip, "word/document.xml")?;
    let (paragraphs, _) = parse_docx_paragraphs(&xml);
    Ok(paragraphs.join("\n\n"))
}

fn parse_docx_paragraphs(xml: &str) -> (Vec<String>, Vec<String>) {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut in_p = false;
    let mut in_t = false;
    let mut cur_p = String::new();
    let mut cur_heading_level: Option<u8> = None;
    let mut paragraphs = Vec::new();
    let mut headings = Vec::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let local = local_name(qname.as_ref());
                match local {
                    "p" => {
                        in_p = true;
                        cur_p.clear();
                        cur_heading_level = None;
                    }
                    "t" if in_p => in_t = true,
                    "pStyle" if in_p => {
                        cur_heading_level = detect_heading_level(&e);
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let local = local_name(qname.as_ref());
                if in_p && local == "pStyle" {
                    cur_heading_level = detect_heading_level(&e);
                } else if in_p && (local == "br" || local == "cr") {
                    cur_p.push('\n');
                }
            }
            Ok(Event::Text(e)) if in_t => {
                cur_p.push_str(&unescape_xml_basic(e.as_ref()));
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let local = local_name(qname.as_ref());
                if local == "t" {
                    in_t = false;
                } else if local == "p" && in_p {
                    in_p = false;
                    let trimmed = cur_p.trim();
                    if !trimmed.is_empty() {
                        if let Some(lvl) = cur_heading_level {
                            let hashes = "#".repeat(lvl.clamp(1, 6) as usize);
                            headings.push(format!("{hashes} {trimmed}"));
                            paragraphs.push(format!("{hashes} {trimmed}"));
                        } else {
                            paragraphs.push(trimmed.to_string());
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    (paragraphs, headings)
}

fn detect_heading_level(e: &quick_xml::events::BytesStart<'_>) -> Option<u8> {
    for attr in e.attributes().flatten() {
        let key = local_name(attr.key.as_ref());
        if key == "val" {
            let v = attr.value.to_ascii_lowercase();
            if v == "title" {
                return Some(1);
            }
            if let Some(rest) = v.strip_prefix("heading") {
                if let Ok(n) = rest.trim().parse::<u8>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn inspect_pptx(path: &Path, rel: &str) -> Result<String> {
    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| CoreError::Internal(format!("打开 PPTX '{rel}' 失败: {e}")))?;
    let slide_names = list_numbered_slides(&mut zip);
    let mut out = format!(
        "文档: {rel}\n格式: PPTX\n幻灯片数: {}\n",
        slide_names.len()
    );
    let mut titles = Vec::new();
    for (idx, name) in slide_names.iter().take(20).enumerate() {
        if let Ok(xml) = read_zip_entry_string(&mut zip, name) {
            let texts = extract_xml_text_nodes(&xml, "t");
            let head = texts.into_iter().take(2).collect::<Vec<_>>().join(" / ");
            let clipped: String = head.chars().take(100).collect();
            titles.push(format!("Slide {}: {clipped}", idx + 1));
        }
    }
    if !titles.is_empty() {
        out.push_str(&format!("页面大纲:\n{}\n", titles.join("\n")));
    }
    Ok(out)
}

fn read_pptx_slides(
    path: &Path,
    rel: &str,
    start_page: u32,
    end_page: u32,
    max_chars: usize,
) -> Result<String> {
    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| CoreError::Internal(format!("打开 PPTX 失败: {e}")))?;
    let slide_names = list_numbered_slides(&mut zip);
    let total = slide_names.len() as u32;
    if total == 0 {
        return Ok(format!("PPTX '{rel}' 无幻灯片。"));
    }
    let s = start_page.clamp(1, total);
    let e = end_page.clamp(s, total).min(s + 9);
    let mut out = format!("=== {rel} (Slides {s}-{e} / {total}) ===\n");
    for idx in s..=e {
        let name = &slide_names[(idx - 1) as usize];
        if let Ok(xml) = read_zip_entry_string(&mut zip, name) {
            let texts = extract_xml_text_nodes(&xml, "t");
            out.push_str(&format!("\n## Slide {idx}\n{}\n", texts.join("\n")));
        }
    }
    Ok(out.chars().take(max_chars).collect())
}

fn list_numbered_slides(zip: &mut ZipArchive<File>) -> Vec<String> {
    let mut items: Vec<(u32, String)> = Vec::new();
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            let n = entry.name().to_string();
            if let Some(rest) = n.strip_prefix("ppt/slides/slide") {
                if let Some(num_s) = rest.strip_suffix(".xml") {
                    if let Ok(num) = num_s.parse::<u32>() {
                        items.push((num, n));
                    }
                }
            }
        }
    }
    items.sort_by_key(|(num, _)| *num);
    items.into_iter().map(|(_, n)| n).collect()
}

fn inspect_xlsx(path: &Path, rel: &str) -> Result<String> {
    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| CoreError::Internal(format!("打开 XLSX '{rel}' 失败: {e}")))?;
    let mut sheets = Vec::new();
    if let Ok(xml) = read_zip_entry_string(&mut zip, "xl/workbook.xml") {
        let mut reader = Reader::from_str(&xml);
        let mut buf = Vec::new();
        loop {
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                    if local_name(e.name().as_ref()) == "sheet" {
                        for attr in e.attributes().flatten() {
                            if local_name(attr.key.as_ref()) == "name" {
                                sheets.push(attr.value.to_string());
                            }
                        }
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
            buf.clear();
        }
    }
    Ok(format!(
        "文档: {rel}\n格式: XLSX\n工作表数量: {}\n工作表列表: {}\n",
        sheets.len(),
        sheets.join(", ")
    ))
}

fn extract_xlsx_preview(path: &Path, max_strings: usize) -> Result<String> {
    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| CoreError::Internal(format!("打开 XLSX 失败: {e}")))?;
    if let Ok(xml) = read_zip_entry_string(&mut zip, "xl/sharedStrings.xml") {
        let texts = extract_xml_text_nodes(&xml, "t");
        let sample = texts.into_iter().take(max_strings).collect::<Vec<_>>().join(" | ");
        return Ok(format!("共享字符串表预览:\n{sample}"));
    }
    Ok("未找到 sharedStrings.xml，可能为纯数值表格。".to_string())
}

fn inspect_epub(path: &Path, rel: &str) -> Result<String> {
    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| CoreError::Internal(format!("打开 EPUB '{rel}' 失败: {e}")))?;
    let mut chapters = 0usize;
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            let n = entry.name().to_ascii_lowercase();
            if n.ends_with(".xhtml") || n.ends_with(".html") {
                chapters += 1;
            }
        }
    }
    Ok(format!("文档: {rel}\n格式: EPUB\n章节/HTML 数: {chapters}\n"))
}

fn extract_epub_text(path: &Path) -> Result<String> {
    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| CoreError::Internal(format!("打开 EPUB 失败: {e}")))?;
    let mut names = Vec::new();
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            let n = entry.name().to_string();
            let nl = n.to_ascii_lowercase();
            if nl.ends_with(".xhtml") || nl.ends_with(".html") {
                names.push(n);
            }
        }
    }
    names.sort();
    let mut out = String::new();
    for n in names.into_iter().take(5) {
        if let Ok(xml) = read_zip_entry_string(&mut zip, &n) {
            let stripped = strip_html_tags(&xml);
            if !stripped.is_empty() {
                out.push_str(&stripped);
                out.push_str("\n\n");
            }
        }
        if out.chars().count() > 8000 {
            break;
        }
    }
    Ok(out)
}

fn read_zip_entry_string(zip: &mut ZipArchive<File>, name: &str) -> Result<String> {
    let mut entry = zip
        .by_name(name)
        .map_err(|_| CoreError::NotFound(format!("压缩包内未找到 {name}")))?;
    let mut s = String::new();
    entry.read_to_string(&mut s)?;
    Ok(s)
}

fn extract_xml_text_nodes(xml: &str, target_tag: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    let mut in_tag = false;
    let mut out = Vec::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if local_name(e.name().as_ref()) == target_tag => {
                in_tag = true;
            }
            Ok(Event::Text(e)) if in_tag => {
                let dec = unescape_xml_basic(e.as_ref());
                let t = dec.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
            }
            Ok(Event::End(e)) if local_name(e.name().as_ref()) == target_tag => {
                in_tag = false;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn local_name(name: &str) -> &str {
    match name.rfind(':') {
        Some(idx) => &name[idx + 1..],
        None => name,
    }
}

fn unescape_xml_basic(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn strip_html_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
