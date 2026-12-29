/**
 * Split a Markdown document into its exact YAML frontmatter prefix (if any) and body.
 * Preserving the prefix verbatim ensures WYSIWYG edits never lose unknown fields or metadata.
 */
export function splitFrontmatter(raw: string): { prefix: string; body: string } {
  const normalized = raw.replace(/\r\n/g, '\n');
  if (!normalized.startsWith('---\n')) {
    return { prefix: '', body: normalized };
  }
  const end = normalized.indexOf('\n---\n', 4);
  if (end === -1) {
    if (normalized.endsWith('\n---')) {
      return { prefix: normalized + '\n', body: '' };
    }
    return { prefix: '', body: normalized };
  }
  let bodyStart = end + 5;
  while (normalized[bodyStart] === '\n') bodyStart++;
  return {
    prefix: normalized.slice(0, end + 5),
    body: normalized.slice(bodyStart),
  };
}

export function joinFrontmatter(prefix: string, body: string): string {
  const cleanBody = body.replace(/\r\n/g, '\n').replace(/^\n+/, '').replace(/\s+$/, '');
  if (!prefix) {
    return cleanBody ? `${cleanBody}\n` : '';
  }
  return cleanBody ? `${prefix}\n${cleanBody}\n` : `${prefix}\n`;
}

function escapeHtml(s: string): string {
  return s
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function renderInline(text: string): string {
  let out = escapeHtml(text);
  // Inline code first
  const codeSlots: string[] = [];
  out = out.replace(/`([^`]+)`/g, (_m, code) => {
    const idx = codeSlots.length;
    codeSlots.push(`<code>${code}</code>`);
    return `\u0000CODE${idx}\u0000`;
  });
  // Links [label](url)
  out = out.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (_m, label, href) => {
    const safeHref = href.replace(/"/g, '&quot;');
    const isCtx = href.startsWith('ctxa://');
    return `<a href="${safeHref}"${isCtx ? ` data-ctx="${safeHref}"` : ''}>${label}</a>`;
  });
  // Bold **text**
  out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
  // Italic *text*
  out = out.replace(/\*([^*\n]+)\*/g, '<em>$1</em>');
  // Restore code slots
  out = out.replace(/\u0000CODE(\d+)\u0000/g, (_m, i) => codeSlots[Number(i)] ?? '');
  return out;
}

/** Convert Markdown body into clean HTML for the WYSIWYG contentEditable surface. */
export function markdownToHtml(md: string): string {
  const lines = md.replace(/\r\n/g, '\n').split('\n');
  const html: string[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    // Fenced code block
    if (line.trimStart().startsWith('```')) {
      const lang = line.trimStart().slice(3).trim();
      const buf: string[] = [];
      i++;
      while (i < lines.length && !lines[i].trimStart().startsWith('```')) {
        buf.push(lines[i]);
        i++;
      }
      if (i < lines.length) i++;
      html.push(
        `<pre${lang ? ` data-lang="${escapeHtml(lang)}"` : ''}><code>${escapeHtml(buf.join('\n'))}</code></pre>`,
      );
      continue;
    }

    // Blank line
    if (line.trim() === '') {
      i++;
      continue;
    }

    // Headings
    const hMatch = line.match(/^(#{1,3})\s+(.*)$/);
    if (hMatch) {
      const level = hMatch[1].length;
      html.push(`<h${level}>${renderInline(hMatch[2])}</h${level}>`);
      i++;
      continue;
    }

    // Horizontal rule
    if (/^(\s*[-*_]\s*){3,}$/.test(line)) {
      html.push('<hr />');
      i++;
      continue;
    }

    // Blockquote
    if (line.trimStart().startsWith('>')) {
      const buf: string[] = [];
      while (i < lines.length && lines[i].trimStart().startsWith('>')) {
        buf.push(lines[i].replace(/^\s*>\s?/, ''));
        i++;
      }
      html.push(`<blockquote>${buf.map(renderInline).join('<br />')}</blockquote>`);
      continue;
    }

    // Unordered list
    if (/^\s*[-*]\s+/.test(line)) {
      const items: string[] = [];
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        items.push(`<li>${renderInline(lines[i].replace(/^\s*[-*]\s+/, ''))}</li>`);
        i++;
      }
      html.push(`<ul>${items.join('')}</ul>`);
      continue;
    }

    // Ordered list
    if (/^\s*\d+\.\s+/.test(line)) {
      const items: string[] = [];
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        items.push(`<li>${renderInline(lines[i].replace(/^\s*\d+\.\s+/, ''))}</li>`);
        i++;
      }
      html.push(`<ol>${items.join('')}</ol>`);
      continue;
    }

    // Table
    if (line.trim().startsWith('|') && i + 1 < lines.length && /^\s*\|?[\s:|-]+\|/.test(lines[i + 1])) {
      const parseRow = (r: string) =>
        r
          .trim()
          .replace(/^\|/, '')
          .replace(/\|$/, '')
          .split('|')
          .map((c) => c.trim());
      const headers = parseRow(line);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].trim().startsWith('|')) {
        rows.push(parseRow(lines[i]));
        i++;
      }
      const thead = `<thead><tr>${headers.map((h) => `<th>${renderInline(h)}</th>`).join('')}</tr></thead>`;
      const tbody = `<tbody>${rows.map((r) => `<tr>${r.map((c) => `<td>${renderInline(c)}</td>`).join('')}</tr>`).join('')}</tbody>`;
      html.push(`<table>${thead}${tbody}</table>`);
      continue;
    }

    // Paragraph (collect consecutive plain lines)
    const pLines: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() !== '' &&
      !lines[i].trimStart().startsWith('```') &&
      !lines[i].trimStart().startsWith('#') &&
      !lines[i].trimStart().startsWith('>') &&
      !/^\s*[-*]\s+/.test(lines[i]) &&
      !/^\s*\d+\.\s+/.test(lines[i])
    ) {
      pLines.push(lines[i]);
      i++;
    }
    html.push(`<p>${pLines.map(renderInline).join('<br />')}</p>`);
  }

  return html.join('\n') || '<p><br /></p>';
}

function serializeInline(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) {
    return (node.textContent ?? '').replace(/\u00a0/g, ' ');
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return '';
  const el = node as HTMLElement;
  const tag = el.tagName.toLowerCase();
  const inner = Array.from(el.childNodes).map(serializeInline).join('');

  switch (tag) {
    case 'br':
      return '\n';
    case 'strong':
    case 'b':
      return inner ? `**${inner}**` : '';
    case 'em':
    case 'i':
      return inner ? `*${inner}*` : '';
    case 'code':
      return inner ? `\`${inner}\`` : '';
    case 'a': {
      const href = el.getAttribute('data-ctx') || el.getAttribute('href') || '';
      return href ? `[${inner}](${href})` : inner;
    }
    default:
      return inner;
  }
}

/** Convert the contentEditable DOM back into clean Markdown. */
export function htmlToMarkdown(root: HTMLElement): string {
  const blocks: string[] = [];

  for (const node of Array.from(root.childNodes)) {
    if (node.nodeType === Node.TEXT_NODE) {
      const text = (node.textContent ?? '').trim();
      if (text) blocks.push(text);
      continue;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) continue;
    const el = node as HTMLElement;
    const tag = el.tagName.toLowerCase();

    if (tag === 'h1') blocks.push(`# ${serializeInline(el).trim()}`);
    else if (tag === 'h2') blocks.push(`## ${serializeInline(el).trim()}`);
    else if (tag === 'h3') blocks.push(`### ${serializeInline(el).trim()}`);
    else if (tag === 'hr') blocks.push('---');
    else if (tag === 'pre') {
      const lang = el.getAttribute('data-lang') ?? '';
      const codeEl = el.querySelector('code');
      const code = (codeEl ? codeEl.textContent : el.textContent) ?? '';
      blocks.push(`\`\`\`${lang}\n${code.replace(/\n$/, '')}\n\`\`\``);
    } else if (tag === 'blockquote') {
      const text = serializeInline(el).trim();
      blocks.push(
        text
          .split('\n')
          .map((l) => `> ${l}`)
          .join('\n'),
      );
    } else if (tag === 'ul') {
      const items = Array.from(el.children)
        .filter((c) => c.tagName.toLowerCase() === 'li')
        .map((li) => `- ${serializeInline(li).trim()}`);
      if (items.length) blocks.push(items.join('\n'));
    } else if (tag === 'ol') {
      const items = Array.from(el.children)
        .filter((c) => c.tagName.toLowerCase() === 'li')
        .map((li, idx) => `${idx + 1}. ${serializeInline(li).trim()}`);
      if (items.length) blocks.push(items.join('\n'));
    } else if (tag === 'table') {
      const trs = Array.from(el.querySelectorAll('tr'));
      if (trs.length > 0) {
        const rows = trs.map((tr) =>
          Array.from(tr.children).map((cell) => serializeInline(cell).trim().replace(/\|/g, '\\|')),
        );
        const header = rows[0];
        const mdRows = [
          `| ${header.join(' | ')} |`,
          `| ${header.map(() => '---').join(' | ')} |`,
          ...rows.slice(1).map((r) => `| ${r.join(' | ')} |`),
        ];
        blocks.push(mdRows.join('\n'));
      }
    } else {
      const text = serializeInline(el).replace(/\n+$/g, '').trimEnd();
      if (text.trim()) blocks.push(text);
    }
  }

  return blocks.join('\n\n').trim();
}
