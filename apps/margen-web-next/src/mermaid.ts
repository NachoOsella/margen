// Zero-dependency Mermaid SVG renderer styled with Obsidian's Material Gruvbox CSS tokens.
// Supports flowcharts/graphs (TD/TB/LR/RL/BT), sequence diagrams, state diagrams, and pie charts.

const ESCAPES: Record<string, string> = {
  '&': '&amp;',
  '<': '&lt;',
  '>': '&gt;',
  '"': '&quot;',
  "'": '&#39;',
};

function esc(value: string): string {
  return value.replace(/[&<>"']/g, (ch) => ESCAPES[ch]);
}

function measureText(label: string, fontSize = 12.5): number {
  const lines = label.split('\n');
  const longest = Math.max(1, ...lines.map((line) => line.length));
  return longest * fontSize * 0.62;
}

export type MermaidResult = {
  kind: string;
  svg: string;
};

export function renderMermaidSvg(raw: string): MermaidResult | null {
  const lines = raw
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith('%%'));
  if (!lines.length) return null;

  const head = lines[0];
  if (/^(?:flowchart|graph)\b/i.test(head)) {
    return renderFlowchart(lines);
  }
  if (/^sequenceDiagram\b/i.test(head)) {
    return renderSequence(lines.slice(1));
  }
  if (/^stateDiagram(?:-v2)?\b/i.test(head)) {
    return renderState(lines.slice(1));
  }
  if (/^pie\b/i.test(head)) {
    return renderPie(lines);
  }
  return null;
}

type NodeShape = 'rect' | 'rounded' | 'stadium' | 'diamond' | 'circle' | 'database' | 'start' | 'end';

type GraphNode = {
  id: string;
  label: string;
  shape: NodeShape;
  layer: number;
  order: number;
  x: number;
  y: number;
  w: number;
  h: number;
};

type GraphEdge = {
  from: string;
  to: string;
  label: string;
  dashed: boolean;
  thick: boolean;
};

function parseNodeToken(token: string): { id: string; label?: string; shape?: NodeShape } | null {
  const trimmed = token.trim();
  if (!trimmed) return null;
  if (trimmed === '[*]') return { id: '[*]', label: '', shape: 'start' };
  const patterns: Array<[RegExp, NodeShape]> = [
    [/^([A-Za-z0-9_.-]+)\(\((.+)\)\)$/, 'circle'],
    [/^([A-Za-z0-9_.-]+)\(\[(.+)\]\)$/, 'stadium'],
    [/^([A-Za-z0-9_.-]+)\[\((.+)\)\]$/, 'database'],
    [/^([A-Za-z0-9_.-]+)\{(.+)\}$/, 'diamond'],
    [/^([A-Za-z0-9_.-]+)\((.+)\)$/, 'rounded'],
    [/^([A-Za-z0-9_.-]+)\[(.+)\]$/, 'rect'],
  ];
  for (const [re, shape] of patterns) {
    const match = re.exec(trimmed);
    if (match) {
      const label = match[2].trim().replace(/^["']|["']$/g, '').replace(/<br\s*\/?>/gi, '\n');
      return { id: match[1], label, shape };
    }
  }
  const bare = /^([A-Za-z0-9_.-]+)$/.exec(trimmed);
  if (bare) return { id: bare[1] };
  return null;
}

function renderFlowchart(lines: string[]): MermaidResult | null {
  const dirMatch = /^(?:flowchart|graph)\s+(TD|TB|LR|RL|BT)/i.exec(lines[0]);
  const dir = (dirMatch?.[1] ?? 'TD').toUpperCase();
  const horizontal = dir === 'LR' || dir === 'RL';
  const reversed = dir === 'RL' || dir === 'BT';

  const nodes = new Map<string, GraphNode>();
  const edges: GraphEdge[] = [];

  const ensureNode = (rawToken: string): string | null => {
    const parsed = parseNodeToken(rawToken);
    if (!parsed) return null;
    const existing = nodes.get(parsed.id);
    if (existing) {
      if (parsed.label !== undefined) existing.label = parsed.label;
      if (parsed.shape) existing.shape = parsed.shape;
      return parsed.id;
    }
    nodes.set(parsed.id, {
      id: parsed.id,
      label: parsed.label ?? parsed.id,
      shape: parsed.shape ?? 'rect',
      layer: 0,
      order: nodes.size,
      x: 0,
      y: 0,
      w: 90,
      h: 40,
    });
    return parsed.id;
  };

  for (const line of lines.slice(1)) {
    if (/^(?:subgraph\b|end\b|classDef\b|class\b|style\b|linkStyle\b|direction\b)/i.test(line)) {
      continue;
    }
    // Supports `A --> B`, `A -->|label| B`, `A -- label --> B`, `A -.-> B`, `A ==> B`
    const edgeMatch =
      /^(.+?)\s+(?:--\s+([^->|]+?)\s+(-->|-.->|==>)|(-->|-.->|==>|---)\s*(?:\|([^|]+)\|)?)\s+(.+)$/.exec(line);
    if (edgeMatch) {
      const from = ensureNode(edgeMatch[1]);
      const to = ensureNode(edgeMatch[6]);
      if (from && to) {
        const op = edgeMatch[3] || edgeMatch[4] || '-->';
        const label = (edgeMatch[2] || edgeMatch[5] || '').trim();
        edges.push({
          from,
          to,
          label,
          dashed: op.includes('.'),
          thick: op.includes('='),
        });
      }
      continue;
    }
    ensureNode(line);
  }

  if (!nodes.size) return null;
  return layoutAndDrawGraph([...nodes.values()], edges, horizontal, reversed, 'Flowchart');
}

function renderState(lines: string[]): MermaidResult | null {
  const nodes = new Map<string, GraphNode>();
  const edges: GraphEdge[] = [];
  let startCount = 0;
  let endCount = 0;

  const ensureState = (raw: string, isSource: boolean): string => {
    const trimmed = raw.trim();
    if (trimmed === '[*]') {
      const id = isSource ? `__start_${startCount++}` : `__end_${endCount++}`;
      nodes.set(id, {
        id,
        label: '',
        shape: isSource ? 'start' : 'end',
        layer: 0,
        order: nodes.size,
        x: 0,
        y: 0,
        w: 24,
        h: 24,
      });
      return id;
    }
    if (!nodes.has(trimmed)) {
      nodes.set(trimmed, {
        id: trimmed,
        label: trimmed,
        shape: 'rounded',
        layer: 0,
        order: nodes.size,
        x: 0,
        y: 0,
        w: 90,
        h: 40,
      });
    }
    return trimmed;
  };

  for (const line of lines) {
    const trans = /^(.+?)\s*-->\s*([^:]+?)(?:\s*:\s*(.+))?$/.exec(line);
    if (trans) {
      const from = ensureState(trans[1], true);
      const to = ensureState(trans[2], false);
      edges.push({ from, to, label: (trans[3] ?? '').trim(), dashed: false, thick: false });
      continue;
    }
    const desc = /^state\s+"([^"]+)"\s+as\s+([A-Za-z0-9_.-]+)/i.exec(line);
    if (desc) {
      const id = ensureState(desc[2], false);
      const node = nodes.get(id);
      if (node) node.label = desc[1];
    }
  }

  if (!nodes.size) return null;
  return layoutAndDrawGraph([...nodes.values()], edges, false, false, 'State diagram');
}

function layoutAndDrawGraph(
  nodeList: GraphNode[],
  edges: GraphEdge[],
  horizontal: boolean,
  reversed: boolean,
  kind: string,
): MermaidResult {
  const byId = new Map(nodeList.map((node) => [node.id, node]));

  for (const node of nodeList) {
    if (node.shape === 'start' || node.shape === 'end') {
      node.w = 24;
      node.h = 24;
      continue;
    }
    const textW = measureText(node.label, 12.5);
    const lineCount = node.label.split('\n').length;
    const textH = lineCount * 17;
    if (node.shape === 'diamond') {
      node.w = Math.max(96, textW + 46);
      node.h = Math.max(58, textH + 34);
    } else if (node.shape === 'circle') {
      const d = Math.max(60, Math.max(textW, textH) + 28);
      node.w = d;
      node.h = d;
    } else {
      node.w = Math.max(84, textW + 28);
      node.h = Math.max(38, textH + 20);
    }
  }

  // Assign layers via Bellman-style relaxation bounded by node count (cycle-safe).
  const maxLayer = Math.max(0, nodeList.length - 1);
  for (let pass = 0; pass < nodeList.length; pass += 1) {
    let changed = false;
    for (const edge of edges) {
      if (edge.from === edge.to) continue;
      const a = byId.get(edge.from);
      const b = byId.get(edge.to);
      if (a && b && b.layer <= a.layer && a.layer < maxLayer) {
        b.layer = a.layer + 1;
        changed = true;
      }
    }
    if (!changed) break;
  }

  const layers = new Map<number, GraphNode[]>();
  for (const node of nodeList) {
    const group = layers.get(node.layer) ?? [];
    group.push(node);
    layers.set(node.layer, group);
  }
  const layerKeys = [...layers.keys()].sort((a, b) => (reversed ? b - a : a - b));

  const pad = 20;
  const layerGap = 54;
  const crossGap = 28;

  // Measure spans along the cross-axis to center each layer cleanly.
  const layerCross = layerKeys.map((k) => {
    const group = layers.get(k) ?? [];
    return (
      group.reduce((acc, n) => acc + (horizontal ? n.h : n.w), 0) +
      Math.max(0, group.length - 1) * crossGap
    );
  });
  const maxCross = Math.max(120, ...layerCross);

  let mainCursor = pad;
  for (let idx = 0; idx < layerKeys.length; idx += 1) {
    const group = layers.get(layerKeys[idx]) ?? [];
    const depth = Math.max(...group.map((n) => (horizontal ? n.w : n.h)));
    let crossCursor = pad + (maxCross - layerCross[idx]) / 2;
    for (const node of group) {
      if (horizontal) {
        node.x = mainCursor + (depth - node.w) / 2;
        node.y = crossCursor;
        crossCursor += node.h + crossGap;
      } else {
        node.x = crossCursor;
        node.y = mainCursor + (depth - node.h) / 2;
        crossCursor += node.w + crossGap;
      }
    }
    mainCursor += depth + layerGap;
  }

  const width = horizontal ? mainCursor - layerGap + pad : maxCross + pad * 2;
  const height = horizontal ? maxCross + pad * 2 : mainCursor - layerGap + pad;
  const markerId = `mg-arrow-${Math.abs(hashString(kind + nodeList.map((n) => n.id).join(',')))}`;

  const edgeSvg: string[] = [];
  for (const edge of edges) {
    const a = byId.get(edge.from);
    const b = byId.get(edge.to);
    if (!a || !b) continue;
    let x1: number;
    let y1: number;
    let x2: number;
    let y2: number;
    if (horizontal) {
      const forward = a.x <= b.x;
      x1 = forward ? a.x + a.w : a.x;
      y1 = a.y + a.h / 2;
      x2 = forward ? b.x : b.x + b.w;
      y2 = b.y + b.h / 2;
    } else {
      const forward = a.y <= b.y;
      x1 = a.x + a.w / 2;
      y1 = forward ? a.y + a.h : a.y;
      x2 = b.x + b.w / 2;
      y2 = forward ? b.y : b.y + b.h;
    }
    const mx = (x1 + x2) / 2;
    const my = (y1 + y2) / 2;
    const d = horizontal
      ? `M ${x1} ${y1} C ${mx} ${y1}, ${mx} ${y2}, ${x2} ${y2}`
      : `M ${x1} ${y1} C ${x1} ${my}, ${x2} ${my}, ${x2} ${y2}`;
    const dash = edge.dashed ? ' stroke-dasharray="5 4"' : '';
    const sw = edge.thick ? '2.2' : '1.5';
    edgeSvg.push(
      `<path class="mg-edge" d="${d}" fill="none" stroke-width="${sw}"${dash} marker-end="url(#${markerId})" />`,
    );
    if (edge.label) {
      const lw = measureText(edge.label, 11) + 14;
      const lh = 20;
      edgeSvg.push(
        `<rect class="mg-edge-pill" x="${mx - lw / 2}" y="${my - lh / 2}" width="${lw}" height="${lh}" rx="4" />` +
          `<text class="mg-edge-label" x="${mx}" y="${my + 3.5}" text-anchor="middle">${esc(edge.label)}</text>`,
      );
    }
  }

  const nodeSvg = nodeList.map((node) => {
    const cx = node.x + node.w / 2;
    const cy = node.y + node.h / 2;
    let body = '';
    if (node.shape === 'start') {
      body = `<circle class="mg-start" cx="${cx}" cy="${cy}" r="9.5" />`;
    } else if (node.shape === 'end') {
      body =
        `<circle class="mg-end-ring" cx="${cx}" cy="${cy}" r="10" fill="none" stroke-width="1.5" />` +
        `<circle class="mg-end-dot" cx="${cx}" cy="${cy}" r="5" />`;
    } else if (node.shape === 'diamond') {
      const pts = `${cx},${node.y} ${node.x + node.w},${cy} ${cx},${node.y + node.h} ${node.x},${cy}`;
      body = `<polygon class="mg-node mg-decision" points="${pts}" />`;
    } else if (node.shape === 'circle') {
      body = `<circle class="mg-node" cx="${cx}" cy="${cy}" r="${node.w / 2}" />`;
    } else if (node.shape === 'database') {
      const rx = node.w / 2;
      const ry = 7;
      body =
        `<path class="mg-node" d="M ${node.x} ${node.y + ry} A ${rx} ${ry} 0 0 1 ${node.x + node.w} ${node.y + ry} L ${node.x + node.w} ${node.y + node.h - ry} A ${rx} ${ry} 0 0 1 ${node.x} ${node.y + node.h - ry} Z" />` +
        `<ellipse class="mg-node-cap" cx="${cx}" cy="${node.y + ry}" rx="${rx}" ry="${ry}" />`;
    } else {
      const rx = node.shape === 'stadium' ? node.h / 2 : node.shape === 'rounded' ? 10 : 5;
      body = `<rect class="mg-node" x="${node.x}" y="${node.y}" width="${node.w}" height="${node.h}" rx="${rx}" />`;
    }
    const labelLines = node.label ? node.label.split('\n') : [];
    const textSvg = labelLines
      .map((line, i) => {
        const y = cy + (i - (labelLines.length - 1) / 2) * 16 + 4;
        return `<text class="mg-label" x="${cx}" y="${y}" text-anchor="middle">${esc(line)}</text>`;
      })
      .join('');
    return `<g>${body}${textSvg}</g>`;
  });

  const svg =
    `<svg class="mg-svg" viewBox="0 0 ${Math.ceil(width)} ${Math.ceil(height)}" width="${Math.ceil(width)}" height="${Math.ceil(height)}" role="img" aria-label="${esc(kind)}">` +
    `<defs><marker id="${markerId}" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">` +
    `<path class="mg-arrow" d="M 0 1 L 10 5 L 0 9 z" /></marker></defs>` +
    `${edgeSvg.join('')}${nodeSvg.join('')}</svg>`;

  return { kind, svg };
}

function renderSequence(lines: string[]): MermaidResult | null {
  const participants: Array<{ id: string; label: string }> = [];
  const pIndex = new Map<string, number>();
  const ensure = (id: string, label?: string): number => {
    const clean = id.trim();
    const existing = pIndex.get(clean);
    if (existing !== undefined) {
      if (label) participants[existing].label = label;
      return existing;
    }
    const idx = participants.length;
    participants.push({ id: clean, label: label || clean });
    pIndex.set(clean, idx);
    return idx;
  };

  type SeqEvent =
    | { kind: 'msg'; from: number; to: number; text: string; dashed: boolean }
    | { kind: 'note'; a: number; b: number; text: string };
  const events: SeqEvent[] = [];

  for (const line of lines) {
    const decl = /^(?:participant|actor)\s+([A-Za-z0-9_.-]+)(?:\s+as\s+(.+))?$/i.exec(line);
    if (decl) {
      ensure(decl[1], decl[2]?.trim());
      continue;
    }
    const note = /^Note\s+(?:over|left of|right of)\s+([^:]+):\s*(.+)$/i.exec(line);
    if (note) {
      const targets = note[1].split(',').map((t) => ensure(t));
      events.push({ kind: 'note', a: targets[0], b: targets[targets.length - 1], text: note[2].trim() });
      continue;
    }
    const msg = /^([A-Za-z0-9_.]+(?:-[A-Za-z0-9_.]+)*)\s*(-->>|->>|-->|->)\s*([A-Za-z0-9_.]+(?:-[A-Za-z0-9_.]+)*)\s*:\s*(.*)$/.exec(
      line,
    );
    if (msg) {
      events.push({
        kind: 'msg',
        from: ensure(msg[1]),
        to: ensure(msg[3]),
        dashed: msg[2].startsWith('--'),
        text: msg[4].trim(),
      });
    }
  }

  if (!participants.length) return null;

  const boxW = Math.max(96, ...participants.map((p) => measureText(p.label, 12.5) + 26));
  const boxH = 36;
  const colGap = 44;
  const padX = 24;
  const padY = 20;
  const rowStep = 46;
  const width = padX * 2 + participants.length * boxW + Math.max(0, participants.length - 1) * colGap;
  const lineStartY = padY + boxH;
  const lineEndY = lineStartY + Math.max(1, events.length) * rowStep + 20;
  const height = lineEndY + 16;
  const cxOf = (idx: number) => padX + idx * (boxW + colGap) + boxW / 2;
  const markerId = `mg-seq-${Math.abs(hashString(participants.map((p) => p.id).join(',')))}`;

  const parts: string[] = [];
  for (let i = 0; i < participants.length; i += 1) {
    const cx = cxOf(i);
    parts.push(
      `<line class="mg-lifeline" x1="${cx}" y1="${lineStartY}" x2="${cx}" y2="${lineEndY}" stroke-dasharray="4 4" />`,
    );
  }
  for (let i = 0; i < participants.length; i += 1) {
    const x = padX + i * (boxW + colGap);
    parts.push(
      `<rect class="mg-actor" x="${x}" y="${padY}" width="${boxW}" height="${boxH}" rx="5" />` +
        `<text class="mg-label mg-strong" x="${x + boxW / 2}" y="${padY + boxH / 2 + 4}" text-anchor="middle">${esc(participants[i].label)}</text>`,
    );
  }

  events.forEach((ev, idx) => {
    const y = lineStartY + (idx + 1) * rowStep - 8;
    if (ev.kind === 'msg') {
      const x1 = cxOf(ev.from);
      const x2 = cxOf(ev.to);
      const dash = ev.dashed ? ' stroke-dasharray="5 4"' : '';
      parts.push(
        `<line class="mg-edge" x1="${x1}" y1="${y}" x2="${x2}" y2="${y}" stroke-width="1.5"${dash} marker-end="url(#${markerId})" />`,
      );
      if (ev.text) {
        parts.push(
          `<text class="mg-label" x="${(x1 + x2) / 2}" y="${y - 8}" text-anchor="middle">${esc(ev.text)}</text>`,
        );
      }
    } else {
      const left = Math.min(cxOf(ev.a), cxOf(ev.b));
      const right = Math.max(cxOf(ev.a), cxOf(ev.b));
      const nw = Math.max(right - left + 40, measureText(ev.text, 12) + 28);
      const nx = (left + right) / 2 - nw / 2;
      const nh = 30;
      parts.push(
        `<rect class="mg-note" x="${nx}" y="${y - nh / 2}" width="${nw}" height="${nh}" rx="4" />` +
          `<text class="mg-label" x="${(left + right) / 2}" y="${y + 4}" text-anchor="middle">${esc(ev.text)}</text>`,
      );
    }
  });

  const svg =
    `<svg class="mg-svg" viewBox="0 0 ${Math.ceil(width)} ${Math.ceil(height)}" width="${Math.ceil(width)}" height="${Math.ceil(height)}" role="img" aria-label="Sequence diagram">` +
    `<defs><marker id="${markerId}" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">` +
    `<path class="mg-arrow" d="M 0 1 L 10 5 L 0 9 z" /></marker></defs>` +
    `${parts.join('')}</svg>`;
  return { kind: 'Sequence diagram', svg };
}

function renderPie(lines: string[]): MermaidResult | null {
  const titleMatch = /^pie(?:\s+showData)?\s+title\s+(.+)$/i.exec(lines[0]);
  const title = titleMatch?.[1]?.trim() ?? '';
  const slices: Array<{ label: string; value: number }> = [];
  for (const line of lines.slice(1)) {
    const match = /^"([^"]+)"\s*:\s*([0-9]+(?:\.[0-9]+)?)$/.exec(line);
    if (match) {
      const value = Number(match[2]);
      if (Number.isFinite(value) && value > 0) slices.push({ label: match[1], value });
    }
  }
  if (!slices.length) return null;
  const total = slices.reduce((sum, s) => sum + s.value, 0);
  const colors = ['#7daea3', '#e78a4e', '#a9b665', '#d3869b', '#d8a657', '#ea6962', '#89b482'];
  const r = 74;
  const top = title ? 36 : 16;
  const cx = 24 + r;
  const cy = top + r;
  const legendX = cx + r + 28;
  const legendW = Math.max(120, ...slices.map((s) => measureText(s.label, 12) + 58));
  const width = legendX + legendW + 16;
  const height = Math.max(cy + r + 20, top + slices.length * 24 + 20);

  let angle = -Math.PI / 2;
  const parts: string[] = [];
  if (title) {
    parts.push(`<text class="mg-label mg-strong" x="${width / 2}" y="20" text-anchor="middle">${esc(title)}</text>`);
  }
  slices.forEach((slice, i) => {
    const span = (slice.value / total) * Math.PI * 2;
    const end = angle + span;
    const x1 = cx + r * Math.cos(angle);
    const y1 = cy + r * Math.sin(angle);
    const x2 = cx + r * Math.cos(end);
    const y2 = cy + r * Math.sin(end);
    const large = span > Math.PI ? 1 : 0;
    const fill = colors[i % colors.length];
    const d =
      slices.length === 1
        ? `M ${cx} ${cy - r} A ${r} ${r} 0 1 1 ${cx - 0.01} ${cy - r} Z`
        : `M ${cx} ${cy} L ${x1} ${y1} A ${r} ${r} 0 ${large} 1 ${x2} ${y2} Z`;
    parts.push(`<path class="mg-slice" d="${d}" fill="${fill}" />`);

    const ly = top + 12 + i * 24;
    const pct = `${Math.round((slice.value / total) * 100)}%`;
    parts.push(
      `<rect x="${legendX}" y="${ly}" width="12" height="12" rx="3" fill="${fill}" />` +
        `<text class="mg-label" x="${legendX + 18}" y="${ly + 10}">${esc(slice.label)}</text>` +
        `<text class="mg-edge-label" x="${width - 16}" y="${ly + 10}" text-anchor="end">${pct}</text>`,
    );
    angle = end;
  });

  const svg =
    `<svg class="mg-svg" viewBox="0 0 ${Math.ceil(width)} ${Math.ceil(height)}" width="${Math.ceil(width)}" height="${Math.ceil(height)}" role="img" aria-label="Pie chart">` +
    `${parts.join('')}</svg>`;
  return { kind: 'Pie chart', svg };
}

function hashString(input: string): number {
  let h = 2166136261;
  for (let i = 0; i < input.length; i += 1) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h | 0;
}
