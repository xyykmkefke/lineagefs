import { getQuickLook, getStack, rawUrl, thumbnailUrl } from './api';
import { buildDiffPair, lineDiff, WipeDiffView } from './diff';
import type { FileMeta, QuickLookData, StackDetail, VersionStack } from './types';

export interface QuickLookCallbacks {
  onClose: () => void;
  onSelectFile: (id: number) => void;
  onOpenExternal: (id: number) => void;
  onPdfDecomp: (id: number) => void;
  onArchive: (id: number) => void;
  onToast: (msg: string, kind?: 'info' | 'ok' | 'warn' | 'error') => void;
}

export class QuickLookController {
  private root: HTMLElement;
  private cb: QuickLookCallbacks;
  private data: QuickLookData | null = null;
  private stack: StackDetail | null = null;
  private activeIndex = 0;
  private pageIndex = 0;
  private diffView: WipeDiffView | null = null;
  private diffMode = false;
  private loading = false;
  isOpen = false;

  constructor(root: HTMLElement, cb: QuickLookCallbacks) {
    this.root = root;
    this.cb = cb;
    this.root.addEventListener('click', (e) => {
      if (e.target === this.root) this.close();
    });
  }

  async open(fileId: number, stackDetail?: StackDetail | null): Promise<void> {
    if (this.loading) return;
    this.loading = true;
    try {
      const data = await getQuickLook(fileId);
      let stack: StackDetail | null = stackDetail ?? null;
      if (!stack && data.file.version_stack_id != null) {
        try {
          stack = await getStack(data.file.version_stack_id);
        } catch {
          stack = null;
        }
      }
      this.data = data;
      this.stack = stack;
      this.activeIndex = stack ? Math.max(0, stack.members.findIndex((m) => m.id === fileId)) : 0;
      this.pageIndex = 0;
      this.diffMode = false;
      this.isOpen = true;
      this.root.classList.remove('hidden');
      this.render();
    } catch (err) {
      this.cb.onToast(`预览失败：${(err as Error).message}`, 'error');
    } finally {
      this.loading = false;
    }
  }

  close(): void {
    if (!this.isOpen) return;
    this.isOpen = false;
    this.destroyDiff();
    this.root.classList.add('hidden');
    this.root.innerHTML = '';
    this.cb.onClose();
  }

  triggerDiff(): void {
    if (!this.isOpen || !this.stack || this.stack.members.length < 2) return;
    this.diffMode = true;
    void this.openDiff();
  }

  private destroyDiff() {
    this.diffView?.destroy();
    this.diffView = null;
  }

  private async loadMember(fileId: number) {
    if (!this.stack) return;
    const idx = this.stack.members.findIndex((m) => m.id === fileId);
    if (idx < 0) return;
    this.activeIndex = idx;
    this.cb.onSelectFile(fileId);
    await this.open(fileId, this.stack);
  }

  private render() {
    if (!this.data) return;
    const file = this.data.file;
    const stack = this.stack;
    const hasStack = !!stack && stack.members.length > 1;
    const headId = stack?.stack.head_file_id;
    const chips = hasStack
      ? stack!.members
          .map((m, i) => {
            const active = m.id === file.id ? 'active' : '';
            const head = m.id === headId ? 'head' : '';
            return `<button class="version-chip ${active} ${head}" data-id="${m.id}" title="${escapeHtml(m.file_name)} · ${formatBytes(m.size_bytes)}">
              <span>v${i + 1}</span>${m.id === headId ? '<i>HEAD</i>' : ''}
            </button>`;
          })
          .join('')
      : '';

    this.root.innerHTML = `
      <div class="ql-panel" role="dialog" aria-modal="true">
        <div class="ql-head">
          <div class="ql-title-wrap">
            <span class="ql-kind-dot kind-${file.kind}"></span>
            <div class="ql-title-text">
              <h2>${escapeHtml(file.file_name)}</h2>
              <div class="ql-sub">
                <span>${kindLabel(file.kind)}</span>
                <span>${formatBytes(file.size_bytes)}</span>
                <span>${formatTime(file.modified_at_ms)}</span>
                ${file.is_pinned ? '<span class="pin-tag">已钉死</span>' : ''}
              </div>
            </div>
          </div>
          <div class="ql-head-actions">
            ${file.kind === 'pdf' ? '<button class="btn ghost" id="ql-pdfdecomp">PdfDecomp 修订</button>' : ''}
            <button class="btn ghost" id="ql-open">打开原文件</button>
            <button class="btn icon" id="ql-close" title="关闭 (Esc)">✕</button>
          </div>
        </div>
        ${hasStack ? `
          <div class="ql-stackbar">
            <div class="ql-stack-left">
              <span class="stack-label">版本栈</span>
              <button class="btn icon small" id="ql-prev" title="上一版本 (←)">‹</button>
              <div class="version-chips">${chips}</div>
              <button class="btn icon small" id="ql-next" title="下一版本 (→)">›</button>
            </div>
            <div class="ql-stack-right">
              <button class="btn accent" id="ql-diff">${this.diffMode ? '返回预览' : 'GPU 卷帘门 Diff'}</button>
              <button class="btn ghost" id="ql-archive">归档旧版本</button>
            </div>
          </div>
        ` : ''}
        <div class="ql-body" id="ql-body"></div>
        <div class="ql-foot">
          <div class="ql-keywords">${this.data.keywords.slice(0, 8).map((k) => `<span class="chip">${escapeHtml(k)}</span>`).join('')}</div>
          <div class="ql-uri" title="${escapeHtml(file.uri)}">${escapeHtml(file.uri)}</div>
        </div>
      </div>`;

    this.root.querySelector('#ql-close')?.addEventListener('click', () => this.close());
    this.root.querySelector('#ql-open')?.addEventListener('click', () => this.cb.onOpenExternal(file.id));
    this.root.querySelector('#ql-pdfdecomp')?.addEventListener('click', () => this.cb.onPdfDecomp(file.id));
    this.root.querySelector('#ql-archive')?.addEventListener('click', () => this.cb.onArchive(file.id));
    this.root.querySelector('#ql-prev')?.addEventListener('click', () => this.cycleVersion(-1));
    this.root.querySelector('#ql-next')?.addEventListener('click', () => this.cycleVersion(1));
    this.root.querySelector('#ql-diff')?.addEventListener('click', () => {
      if (this.diffMode) {
        this.diffMode = false;
        this.destroyDiff();
        this.render();
      } else {
        this.openDiff();
      }
    });
    this.root.querySelectorAll<HTMLButtonElement>('.version-chip').forEach((el) => {
      el.addEventListener('click', () => {
        const id = Number(el.dataset.id);
        if (id && id !== this.data?.file.id) void this.loadMember(id);
      });
    });
    if (this.diffMode) this.openDiff();
    else this.renderBody();
  }

  private renderBody() {
    const body = this.root.querySelector('#ql-body') as HTMLElement | null;
    if (!body || !this.data) return;
    const data = this.data;
    const file = data.file;
    const kind = data.kind || file.kind;

    if (kind === 'pdf') {
      const pages = data.pages ?? [];
      if (pages.length === 0) {
        body.innerHTML = this.emptyBody(data);
        return;
      }
      this.pageIndex = Math.min(this.pageIndex, pages.length - 1);
      body.innerHTML = `
        <div class="pdf-view">
          <div class="pdf-toolbar">
            <button class="btn ghost small" id="pdf-prev" ${this.pageIndex === 0 ? 'disabled' : ''}>‹ 上一页</button>
            <span class="pdf-page-indicator">第 ${this.pageIndex + 1} / ${pages.length} 页</span>
            <button class="btn ghost small" id="pdf-next" ${this.pageIndex >= pages.length - 1 ? 'disabled' : ''}>下一页 ›</button>
            <span class="pdf-note">文本层已解包 · 原始 PDF 零改动</span>
          </div>
          <div class="pdf-page">
            <div class="pdf-page-head"><span>${escapeHtml(file.file_name)}</span><span>PAGE ${this.pageIndex + 1}</span></div>
            <div class="pdf-page-text">${escapeHtml(pages[this.pageIndex] ?? '')}</div>
          </div>
        </div>`;
      body.querySelector('#pdf-prev')?.addEventListener('click', () => {
        if (this.pageIndex > 0) {
          this.pageIndex--;
          this.renderBody();
        }
      });
      body.querySelector('#pdf-next')?.addEventListener('click', () => {
        if (this.pageIndex < pages.length - 1) {
          this.pageIndex++;
          this.renderBody();
        }
      });
      return;
    }

    if (kind === 'table' || kind === 'spreadsheet' || kind === 'data') {
      const rawRows = data.rows ?? [];
      const rows = rawRows.filter((r) => !(r.length === 1 && (r[0].startsWith('xl/') || r[0].startsWith('## '))));
      if (rows.length > 0) {
        const maxRows = Math.min(rows.length, 200);
        const maxCols = Math.min(Math.max(...rows.slice(0, maxRows).map((r) => r.length)), 30);
        const head = rows[0].slice(0, maxCols);
        const rest = rows.slice(1, maxRows);
        body.innerHTML = `
          <div class="table-view">
            <div class="table-meta">${rows.length} 行 × ${maxCols} 列${rows.length > maxRows ? ` · 仅显示前 ${maxRows} 行` : ''}</div>
            <div class="table-scroll">
              <table>
                <thead><tr>${head.map((c) => `<th>${escapeHtml(c)}</th>`).join('')}</tr></thead>
                <tbody>${rest.map((r) => `<tr>${Array.from({ length: maxCols }, (_, i) => `<td>${escapeHtml(r[i] ?? '')}</td>`).join('')}</tr>`).join('')}</tbody>
              </table>
            </div>
          </div>`;
        return;
      }
    }

    if (kind === 'image') {
      body.innerHTML = `
        <div class="image-view">
          <div class="image-stage"><img src="${rawUrl(file.id)}" alt="${escapeHtml(file.file_name)}" /></div>
          <div class="image-meta">${data.mime ?? 'image'} · ${formatBytes(file.size_bytes)}</div>
        </div>`;
      return;
    }

    if (kind === 'audio') {
      body.innerHTML = `
        <div class="media-view">
          <div class="media-art">♪</div>
          <audio controls src="${rawUrl(file.id)}"></audio>
          <div class="media-meta">${escapeHtml(file.file_name)} · ${formatBytes(file.size_bytes)}</div>
        </div>`;
      return;
    }

    if (kind === 'video') {
      body.innerHTML = `
        <div class="media-view">
          <video controls src="${rawUrl(file.id)}"></video>
          <div class="media-meta">${escapeHtml(file.file_name)} · ${formatBytes(file.size_bytes)}</div>
        </div>`;
      return;
    }

    if (kind === 'markdown') {
      const text = data.text ?? '';
      if (text) {
        body.innerHTML = `<div class="markdown-view">${renderMarkdown(text)}</div>`;
        return;
      }
    }

    if (kind === 'code' || kind === 'text' || kind === 'document' || kind === 'ebook' || kind === 'presentation') {
      const text = data.text ?? '';
      if (text) {
        body.innerHTML = `<pre class="code-view"><code>${highlightCode(text, data.language ?? file.extension)}</code></pre>`;
        return;
      }
    }

    if (data.text) {
      body.innerHTML = `<pre class="code-view"><code>${highlightCode(data.text, data.language ?? file.extension)}</code></pre>`;
      return;
    }

    body.innerHTML = this.emptyBody(data);
  }

  private emptyBody(data: QuickLookData): string {
    const file = data.file;
    return `
      <div class="ql-empty">
        <div class="ql-empty-icon">◈</div>
        <h3>${escapeHtml(file.file_name)}</h3>
        <p>${escapeHtml(data.message ?? '该类型暂无内嵌文本预览，可打开原文件查看。')}</p>
        <div class="ql-empty-meta">${kindLabel(file.kind)} · ${formatBytes(file.size_bytes)} · ${data.chunk_count} 个内容分块</div>
        <button class="btn accent" id="ql-empty-open">打开原文件</button>
      </div>`;
  }

  private cycleVersion(delta: number) {
    if (!this.stack || this.stack.members.length < 2) return;
    const n = this.stack.members.length;
    const next = (this.activeIndex + delta + n) % n;
    void this.loadMember(this.stack.members[next].id);
  }

  private async openDiff() {
    if (!this.stack || this.stack.members.length < 2) return;
    const body = this.root.querySelector('#ql-body') as HTMLElement | null;
    if (!body) return;
    this.diffMode = true;
    const btn = this.root.querySelector('#ql-diff');
    if (btn) btn.textContent = '返回预览';
    const members = this.stack.members;
    const head = members[members.length - 1];
    const prev = members[Math.max(0, members.length - 2)];
    const a = prev;
    const b = head;
    body.innerHTML = `
      <div class="diff-view">
        <div class="diff-head">
          <div><span class="diff-tag old">A</span> ${escapeHtml(a.file_name)} <small>v${members.indexOf(a) + 1}</small></div>
          <div class="diff-arrow">→</div>
          <div><span class="diff-tag new">B</span> ${escapeHtml(b.file_name)} <small>v${members.indexOf(b) + 1}</small></div>
          <div class="diff-gpu-badge" id="diff-gpu-badge">GPU 卷帘门</div>
        </div>
        <div class="diff-stage">
          <canvas id="wipe-canvas" width="512" height="512"></canvas>
          <div id="wipe-fallback" class="wipe-fallback-host"></div>
          <div class="diff-label left">A · ${escapeHtml(a.file_name)}</div>
          <div class="diff-label right">B · ${escapeHtml(b.file_name)}</div>
        </div>
        <div class="diff-slider-row">
          <span>A</span>
          <input id="wipe-slider" type="range" min="0" max="100" value="35" />
          <span>B</span>
          <span id="wipe-value" class="mono">35%</span>
        </div>
        <div class="diff-text" id="diff-text"><div class="diff-loading">正在计算文本差异…</div></div>
      </div>`;

    const canvas = body.querySelector('#wipe-canvas') as HTMLCanvasElement;
    const fallback = body.querySelector('#wipe-fallback') as HTMLElement;
    const slider = body.querySelector('#wipe-slider') as HTMLInputElement;
    const valueEl = body.querySelector('#wipe-value') as HTMLElement;
    const badge = body.querySelector('#diff-gpu-badge') as HTMLElement;
    this.destroyDiff();
    this.diffView = new WipeDiffView(canvas, fallback);
    slider.addEventListener('input', () => {
      const v = Number(slider.value) / 100;
      valueEl.textContent = `${slider.value}%`;
      this.diffView?.setValue(v);
    });
    try {
      const pair = await buildDiffPair(a, b);
      await this.diffView.load(pair.canvasA, pair.canvasB, pair.fallbackA, pair.fallbackB);
      badge.textContent = this.diffView.gpuActive ? 'GPU 卷帘门 · WebGPU' : '卷帘门 · CSS fallback';
      const lines = lineDiff(pair.textA, pair.textB, 300);
      const diffEl = body.querySelector('#diff-text') as HTMLElement;
      const changed = lines.filter((l) => l.kind !== 'same').length;
      diffEl.innerHTML = `
        <div class="diff-text-head"><span>文本差异</span><span class="mono">${changed} 行变更</span></div>
        <pre class="diff-lines">${lines
          .map((l) => `<span class="diff-line ${l.kind}">${l.kind === 'add' ? '+' : l.kind === 'del' ? '-' : ' '} ${escapeHtml(l.text)}</span>`)
          .join('\n')}</pre>`;
    } catch (err) {
      this.cb.onToast(`Diff 构建失败：${(err as Error).message}`, 'error');
    }
  }

  handleKey(e: KeyboardEvent): boolean {
    if (!this.isOpen) return false;
    if (e.key === 'Escape') {
      this.close();
      return true;
    }
    if (e.key === 'ArrowLeft') {
      this.cycleVersion(-1);
      return true;
    }
    if (e.key === 'ArrowRight') {
      this.cycleVersion(1);
      return true;
    }
    if (e.key === 'PageUp' && this.data?.kind === 'pdf') {
      if (this.pageIndex > 0) {
        this.pageIndex--;
        this.renderBody();
      }
      return true;
    }
    if (e.key === 'PageDown' && this.data?.kind === 'pdf') {
      const pages = this.data.pages ?? [];
      if (this.pageIndex < pages.length - 1) {
        this.pageIndex++;
        this.renderBody();
      }
      return true;
    }
    return false;
  }
}

export function kindLabel(kind: string): string {
  const map: Record<string, string> = {
    document: '文档',
    spreadsheet: '表格',
    presentation: '演示',
    pdf: 'PDF',
    code: '代码',
    text: '文本',
    image: '图像',
    audio: '音频',
    video: '视频',
    data: '数据',
    archive: '归档',
    ebook: '电子书',
    other: '文件',
  };
  return map[kind] ?? kind;
}

export function formatBytes(n: number): string {
  if (!Number.isFinite(n)) return '0 B';
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(2)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

export function formatTime(ms: number): string {
  if (!ms) return '—';
  const d = new Date(ms);
  const pad = (v: number) => String(v).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function escapeHtml(s: string): string {
  return s
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

const KEYWORDS = new Set([
  'fn', 'let', 'mut', 'pub', 'struct', 'impl', 'use', 'mod', 'match', 'if', 'else', 'for', 'while', 'loop',
  'return', 'async', 'await', 'const', 'function', 'class', 'import', 'export', 'from', 'def', 'self', 'None',
  'True', 'False', 'true', 'false', 'null', 'var', 'type', 'interface', 'enum', 'new', 'this', 'throw', 'try',
  'catch', 'package', 'func', 'go', 'defer', 'range', 'select', 'case', 'switch', 'break', 'continue', 'in',
  'of', 'as', 'is', 'not', 'and', 'or', 'with', 'yield', 'lambda', 'pass', 'raise', 'except', 'finally',
]);

export function highlightCode(text: string, language: string): string {
  const escaped = escapeHtml(text);
  const tokenRe = /(\/\/[^\n]*|#[^\n]*|\/\*[\s\S]*?\*\/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|\b[A-Za-z_][A-Za-z0-9_]*\b|\b\d+(?:\.\d+)?\b)/g;
  let out = '';
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = tokenRe.exec(escaped)) !== null) {
    out += escaped.slice(last, m.index);
    const tok = m[0];
    if (tok.startsWith('//') || tok.startsWith('#') || tok.startsWith('/*')) {
      out += `<span class="tok-comment">${tok}</span>`;
    } else if (tok.startsWith('"') || tok.startsWith("'") || tok.startsWith('`')) {
      out += `<span class="tok-string">${tok}</span>`;
    } else if (/^\d/.test(tok)) {
      out += `<span class="tok-number">${tok}</span>`;
    } else if (KEYWORDS.has(tok)) {
      out += `<span class="tok-keyword">${tok}</span>`;
    } else {
      out += tok;
    }
    last = m.index + tok.length;
  }
  out += escaped.slice(last);
  return out;
}

function renderMarkdown(text: string): string {
  const lines = text.split(/\r?\n/);
  const out: string[] = [];
  let inCode = false;
  let codeBuf: string[] = [];
  let listOpen = false;
  const inline = (s: string) =>
    escapeHtml(s)
      .replace(/`([^`]+)`/g, '<code>$1</code>')
      .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
      .replace(/\*([^*]+)\*/g, '<em>$1</em>')
      .replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2" target="_blank" rel="noreferrer">$1</a>');
  for (const line of lines) {
    if (line.trim().startsWith('```')) {
      if (inCode) {
        out.push(`<pre><code>${highlightCode(codeBuf.join('\n'), '')}</code></pre>`);
        codeBuf = [];
        inCode = false;
      } else {
        inCode = true;
      }
      continue;
    }
    if (inCode) {
      codeBuf.push(line);
      continue;
    }
    if (/^#{1,6}\s/.test(line)) {
      const level = line.match(/^#+/)![0].length;
      out.push(`<h${level}>${inline(line.replace(/^#+\s*/, ''))}</h${level}>`);
    } else if (/^\s*[-*]\s+/.test(line)) {
      if (!listOpen) {
        out.push('<ul>');
        listOpen = true;
      }
      out.push(`<li>${inline(line.replace(/^\s*[-*]\s+/, ''))}</li>`);
    } else if (/^\s*\d+\.\s+/.test(line)) {
      if (!listOpen) {
        out.push('<ol>');
        listOpen = true;
      }
      out.push(`<li>${inline(line.replace(/^\s*\d+\.\s+/, ''))}</li>`);
    } else {
      if (listOpen) {
        out.push('</ul>');
        listOpen = false;
      }
      if (line.trim() === '') out.push('');
      else out.push(`<p>${inline(line)}</p>`);
    }
  }
  if (listOpen) out.push('</ul>');
  if (inCode) out.push(`<pre><code>${highlightCode(codeBuf.join('\n'), '')}</code></pre>`);
  return out.join('\n');
}
