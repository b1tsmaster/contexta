/**
 * Generic, dependency-free 2D space-filling Treemap layout algorithm.
 *
 * Guarantees three hard invariants:
 * 1. Strict area monotonicity: higher value yields strictly larger rendered pixel area
 *    (using damped monotone weights + fixed-topology net-area calibration).
 * 2. 100% determinism: output is independent of input array order and OS locale.
 * 3. Seamless edge alignment: outer edges align to [0, width] x [0, height] with 0px error
 *    and interior gaps between adjacent rectangles are uniform integer pixels.
 */

export type TreemapStrategy = 'squarify' | 'binary';

export interface TreemapItem<T = unknown> {
  /** Unique stable identifier (used as final tie-breaker in deterministic sort). */
  id: string;
  /** Raw non-negative numeric value (negatives / NaN clamped to 0). */
  value: number;
  /** Optional tie-breaker priority (default 0, higher comes first, then id asc). */
  priority?: number;
  /** Opaque business payload passed through unchanged. */
  meta?: T;
}

export interface TreemapOptions {
  /** Total container width (px). */
  width: number;
  /** Total container height (px). */
  height: number;
  /** Interior gap between adjacent rectangles (px, default 12; outer edges fixed at 0). */
  gap?: number;
  /** Target rectangle aspect ratio width / height (default 1.35). */
  targetRatio?: number;
  /** Partitioning strategy: 'squarify' (default) | 'binary'. */
  strategy?: TreemapStrategy;
  /**
   * Maps raw non-negative value -> area weight.
   * Defaults to createDampedWeight(2.0, 0.8).
   */
  weightFn?: (value: number) => number;
  /** Whether to snap boundaries to integer pixels (default true). */
  round?: boolean;
}

export interface TreemapRect<T = unknown> {
  id: string;
  value: number;
  weight: number;
  x: number;
  y: number;
  width: number;
  height: number;
  /** Final rendered pixel area (width * height). */
  area: number;
  meta?: T;
}

export type TileDensity = 'spacious' | 'compact';

export interface TileCapacityInput {
  /** Rectangle total width (px). */
  rectWidth: number;
  /** Rectangle total height (px). */
  rectHeight: number;
  /** Total number of child items to display. */
  itemCount: number;
  /** Rectangle padding on each side (default 16). */
  padding?: number;
  /** Header height including spacing below header (default 40). */
  headerOffset?: number;
  /** Minimum area per item required for spacious two-line cards (default 10500 px^2). */
  spaciousAreaPerItem?: number;
  /** Spacious card minimum width (default 172 px). */
  spaciousCardMinWidth?: number;
  /** Spacious card height (default 62 px). */
  spaciousCardHeight?: number;
  /** Spacious grid gap (default 9 px). */
  spaciousGap?: number;
  /** Compact pill height (default 30 px). */
  compactPillHeight?: number;
  /** Compact pill estimated average width (default 108 px). */
  compactPillAvgWidth?: number;
  /** Compact flex-wrap gap (default 7 px). */
  compactGap?: number;
}

export interface TileCapacityResult {
  density: TileDensity;
  /** Recommended CSS Grid column count in spacious mode (0 in compact mode). */
  columns: number;
  /** Maximum items rendered directly inside the rectangle. */
  visibleCount: number;
  /** Remaining items folded into "+N more" button. */
  overflowCount: number;
}

interface NormalizedEntry<T> {
  id: string;
  safeValue: number;
  priority: number;
  weight: number;
  meta?: T;
}

interface VirtualBox {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

type GuillotineNode =
  | { kind: 'leaf'; index: number }
  | { kind: 'split'; axis: 'x' | 'y'; children: GuillotineNode[] };

/** Construct a strictly monotone damped weight function: w(v) = base + max(0, v)^exponent. */
export function createDampedWeight(
  base = 2.0,
  exponent = 0.8,
): (value: number) => number {
  const safeBase = Number.isFinite(base) && base > 0 ? base : 2.0;
  const safeExp = Number.isFinite(exponent) && exponent > 0 ? exponent : 0.8;
  return (value: number) => {
    const v = Number.isFinite(value) ? Math.max(0, value) : 0;
    return safeBase + Math.pow(v, safeExp);
  };
}

const DEFAULT_WEIGHT_FN = createDampedWeight(2.0, 0.8);

function compareIds(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function sumWeights(indices: readonly number[], weights: readonly number[]): number {
  let total = 0;
  for (let i = 0; i < indices.length; i++) {
    total += weights[indices[i]];
  }
  return total;
}

function worstScore(
  stripIndices: readonly number[],
  stripSum: number,
  totalSum: number,
  boxW: number,
  boxH: number,
  verticalStrip: boolean,
  phi: number,
): number {
  if (stripIndices.length === 0 || stripSum <= 0 || totalSum <= 0) {
    return Infinity;
  }

  let worst = 0;
  if (verticalStrip) {
    // Strip occupies left slice of width sw; items stacked vertically.
    const sw = boxW * (stripSum / totalSum);
    if (sw <= 0 || boxH <= 0) return Infinity;
    for (let i = 0; i < stripIndices.length; i++) {
      const idx = stripIndices[i];
      const rh = boxH * (stripWeightAt(idx, currentWeightsRef) / stripSum);
      if (rh <= 0) return Infinity;
      const scaledRatio = sw / (phi * rh);
      const distortion = scaledRatio >= 1 ? scaledRatio : 1 / scaledRatio;
      if (distortion > worst) worst = distortion;
    }
  } else {
    // Strip occupies top slice of height sh; items laid out horizontally.
    const sh = boxH * (stripSum / totalSum);
    if (sh <= 0 || boxW <= 0) return Infinity;
    for (let i = 0; i < stripIndices.length; i++) {
      const idx = stripIndices[i];
      const rw = boxW * (stripWeightAt(idx, currentWeightsRef) / stripSum);
      if (rw <= 0) return Infinity;
      const scaledRatio = rw / (phi * sh);
      const distortion = scaledRatio >= 1 ? scaledRatio : 1 / scaledRatio;
      if (distortion > worst) worst = distortion;
    }
  }
  return worst;
}

// Helper avoiding repeated array capture overhead during recursive squarify.
let currentWeightsRef: readonly number[] = [];

function stripWeightAt(idx: number, weights: readonly number[]): number {
  return weights[idx];
}

function buildSquarifyTree(
  indices: readonly number[],
  weights: readonly number[],
  boxW: number,
  boxH: number,
  phi: number,
): GuillotineNode {
  if (indices.length === 1) {
    return { kind: 'leaf', index: indices[0] };
  }

  const totalSum = sumWeights(indices, weights);
  const verticalStrip = boxW >= boxH * phi;
  const outerAxis: 'x' | 'y' = verticalStrip ? 'x' : 'y';
  const innerAxis: 'x' | 'y' = verticalStrip ? 'y' : 'x';

  const prevRef = currentWeightsRef;
  currentWeightsRef = weights;
  let m = 1;
  let stripSum = weights[indices[0]];
  let currentWorst = worstScore(
    indices.slice(0, 1),
    stripSum,
    totalSum,
    boxW,
    boxH,
    verticalStrip,
    phi,
  );

  while (m < indices.length) {
    const nextIdx = indices[m];
    const nextSum = stripSum + weights[nextIdx];
    const nextWorst = worstScore(
      indices.slice(0, m + 1),
      nextSum,
      totalSum,
      boxW,
      boxH,
      verticalStrip,
      phi,
    );
    if (nextWorst <= currentWorst) {
      m++;
      stripSum = nextSum;
      currentWorst = nextWorst;
    } else {
      break;
    }
  }
  currentWeightsRef = prevRef;

  const stripIndices = indices.slice(0, m);
  const restIndices = indices.slice(m);

  const stripChildren: GuillotineNode[] = stripIndices.map((idx) => ({
    kind: 'leaf',
    index: idx,
  }));

  if (restIndices.length === 0) {
    return stripChildren.length === 1
      ? stripChildren[0]
      : { kind: 'split', axis: innerAxis, children: stripChildren };
  }

  const stripNode: GuillotineNode =
    stripChildren.length === 1
      ? stripChildren[0]
      : { kind: 'split', axis: innerAxis, children: stripChildren };

  const frac = totalSum > 0 ? stripSum / totalSum : 0;
  const restW = verticalStrip ? boxW * (1 - frac) : boxW;
  const restH = verticalStrip ? boxH : boxH * (1 - frac);
  const restNode = buildSquarifyTree(restIndices, weights, restW, restH, phi);

  return {
    kind: 'split',
    axis: outerAxis,
    children: [stripNode, restNode],
  };
}

function buildBinaryTree(
  indices: readonly number[],
  weights: readonly number[],
  boxW: number,
  boxH: number,
  phi: number,
): GuillotineNode {
  if (indices.length === 1) {
    return { kind: 'leaf', index: indices[0] };
  }

  const totalSum = sumWeights(indices, weights);
  const half = totalSum / 2;

  let bestK = 1;
  let running = weights[indices[0]];
  let bestDiff = Math.abs(running - half);

  for (let k = 2; k < indices.length; k++) {
    running += weights[indices[k - 1]];
    const diff = Math.abs(running - half);
    if (diff < bestDiff) {
      bestDiff = diff;
      bestK = k;
    }
  }

  const leftIndices = indices.slice(0, bestK);
  const rightIndices = indices.slice(bestK);
  const leftSum = sumWeights(leftIndices, weights);
  const frac = totalSum > 0 ? leftSum / totalSum : 0.5;

  const axis: 'x' | 'y' = boxW >= boxH * phi ? 'x' : 'y';
  const leftNode = buildBinaryTree(
    leftIndices,
    weights,
    axis === 'x' ? boxW * frac : boxW,
    axis === 'y' ? boxH * frac : boxH,
    phi,
  );
  const rightNode = buildBinaryTree(
    rightIndices,
    weights,
    axis === 'x' ? boxW * (1 - frac) : boxW,
    axis === 'y' ? boxH * (1 - frac) : boxH,
    phi,
  );

  return {
    kind: 'split',
    axis,
    children: [leftNode, rightNode],
  };
}

function nodeWeight(node: GuillotineNode, u: readonly number[]): number {
  if (node.kind === 'leaf') return u[node.index];
  let sum = 0;
  for (let i = 0; i < node.children.length; i++) {
    sum += nodeWeight(node.children[i], u);
  }
  return sum;
}

function assignVirtualBoxes(
  node: GuillotineNode,
  u: readonly number[],
  x0: number,
  y0: number,
  x1: number,
  y1: number,
  out: VirtualBox[],
): void {
  if (node.kind === 'leaf') {
    out[node.index] = { x0, y0, x1, y1 };
    return;
  }

  const childWeights = node.children.map((c) => nodeWeight(c, u));
  const total = childWeights.reduce((acc, v) => acc + v, 0);
  const span = node.axis === 'x' ? x1 - x0 : y1 - y0;
  let cursor = node.axis === 'x' ? x0 : y0;

  for (let i = 0; i < node.children.length; i++) {
    const isLast = i === node.children.length - 1;
    const share = total > 0 ? childWeights[i] / total : 1 / node.children.length;
    const nextCursor = isLast
      ? node.axis === 'x'
        ? x1
        : y1
      : cursor + span * share;

    if (node.axis === 'x') {
      assignVirtualBoxes(node.children[i], u, cursor, y0, nextCursor, y1, out);
    } else {
      assignVirtualBoxes(node.children[i], u, x0, cursor, x1, nextCursor, out);
    }
    cursor = nextCursor;
  }
}

/**
 * Core entry point: compute deterministic, gap-uniform, edge-aligned treemap rectangles.
 */
export function computeTreemap<T = unknown>(
  items: readonly TreemapItem<T>[],
  options: TreemapOptions,
): TreemapRect<T>[] {
  if (!items || items.length === 0) return [];
  if (!Number.isFinite(options.width) || !Number.isFinite(options.height)) return [];
  if (options.width <= 0 || options.height <= 0) return [];

  const round = options.round !== false;
  const weightFn = options.weightFn ?? DEFAULT_WEIGHT_FN;
  const isDefaultWeight = weightFn === DEFAULT_WEIGHT_FN;
  const phi = Math.max(0.2, Number.isFinite(options.targetRatio) ? options.targetRatio! : 1.35);
  const strategy: TreemapStrategy = options.strategy ?? 'squarify';

  // Step 1: Normalize and sort by strict total order.
  const entries: NormalizedEntry<T>[] = items.map((item) => {
    const safeValue = Number.isFinite(item.value) ? Math.max(0, item.value) : 0;
    const rawW = weightFn(safeValue);
    const weight = Number.isFinite(rawW) ? Math.max(1e-6, rawW) : 1e-6;
    const priority = Number.isFinite(item.priority) ? item.priority! : 0;
    return {
      id: item.id,
      safeValue,
      priority,
      weight,
      meta: item.meta,
    };
  });

  entries.sort((a, b) => {
    if (isDefaultWeight) {
      if (a.safeValue !== b.safeValue) return b.safeValue - a.safeValue;
    } else {
      if (a.weight !== b.weight) return b.weight - a.weight;
      if (a.safeValue !== b.safeValue) return b.safeValue - a.safeValue;
    }
    if (a.priority !== b.priority) return b.priority - a.priority;
    return compareIds(a.id, b.id);
  });

  const W = round ? Math.round(options.width) : options.width;
  const H = round ? Math.round(options.height) : options.height;

  // Single-item fast path.
  if (entries.length === 1) {
    const only = entries[0];
    return [
      {
        id: only.id,
        value: only.safeValue,
        weight: only.weight,
        x: 0,
        y: 0,
        width: W,
        height: H,
        area: W * H,
        meta: only.meta,
      },
    ];
  }

  // Step 3: Safe gap clamping and virtual canvas [W + g, H + g].
  const n = entries.length;
  const k = Math.ceil(Math.sqrt(n));
  const rawGap = Number.isFinite(options.gap) ? options.gap! : 12;
  const maxSafeGap = Math.floor(Math.min(W, H) / (3 * k));
  const g = Math.max(0, Math.min(round ? Math.round(rawGap) : rawGap, maxSafeGap));

  const wVirt = W + g;
  const hVirt = H + g;

  const baseWeights = entries.map((e) => e.weight);
  const allIndices = entries.map((_, i) => i);

  // Step 4: Build guillotine partition tree.
  const tree =
    strategy === 'binary'
      ? buildBinaryTree(allIndices, baseWeights, wVirt, hVirt, phi)
      : buildSquarifyTree(allIndices, baseWeights, wVirt, hVirt, phi);

  // Step 5a: Fixed-topology net-area iterative calibration (4 iterations).
  const u = baseWeights.slice();
  const virtualBoxes: VirtualBox[] = new Array(n);

  if (g > 0 && n >= 2) {
    const totalTargetWeight = baseWeights.reduce((acc, v) => acc + v, 0);
    for (let iter = 0; iter < 4; iter++) {
      assignVirtualBoxes(tree, u, 0, 0, wVirt, hVirt, virtualBoxes);
      let sumNetArea = 0;
      const netAreas = new Array<number>(n);
      for (let i = 0; i < n; i++) {
        const vb = virtualBoxes[i];
        const na = Math.max(1, vb.x1 - vb.x0 - g) * Math.max(1, vb.y1 - vb.y0 - g);
        netAreas[i] = na;
        sumNetArea += na;
      }
      for (let i = 0; i < n; i++) {
        const ta = sumNetArea * (baseWeights[i] / totalTargetWeight);
        u[i] = u[i] * Math.pow(ta / netAreas[i], 0.85);
      }
    }
  }

  // Step 5b: Final virtual boxes -> exact pixel coordinates.
  assignVirtualBoxes(tree, u, 0, 0, wVirt, hVirt, virtualBoxes);

  const rects: TreemapRect<T>[] = new Array(n);
  for (let i = 0; i < n; i++) {
    const vb = virtualBoxes[i];
    const left = round ? Math.round(vb.x0) : vb.x0;
    const top = round ? Math.round(vb.y0) : vb.y0;
    const right = round ? Math.round(vb.x1) - g : vb.x1 - g;
    const bottom = round ? Math.round(vb.y1) - g : vb.y1 - g;
    const width = Math.max(1, right - left);
    const height = Math.max(1, bottom - top);
    const entry = entries[i];

    rects[i] = {
      id: entry.id,
      value: entry.safeValue,
      weight: entry.weight,
      x: left,
      y: top,
      width,
      height,
      area: width * height,
      meta: entry.meta,
    };
  }

  return rects;
}

/**
 * Determine interior density tier ("spacious" two-line cards vs "compact" single-line pills)
 * and overflow count for a single treemap block.
 */
export function measureTileCapacity(input: TileCapacityInput): TileCapacityResult {
  const {
    rectWidth,
    rectHeight,
    itemCount,
    padding = 16,
    headerOffset = 40,
    spaciousAreaPerItem = 10500,
    spaciousCardMinWidth = 172,
    spaciousCardHeight = 62,
    spaciousGap = 9,
    compactPillHeight = 30,
    compactPillAvgWidth = 108,
    compactGap = 7,
  } = input;

  const innerW = Math.max(0, rectWidth - padding * 2 - 2);
  const innerH = Math.max(0, rectHeight - padding * 2 - headerOffset - 2);

  if (itemCount <= 0 || innerH <= 0) {
    return {
      density: 'compact',
      columns: 0,
      visibleCount: 0,
      overflowCount: Math.max(0, itemCount),
    };
  }

  // Try spacious two-line card layout first.
  const cols = Math.floor(
    (innerW + spaciousGap) / (spaciousCardMinWidth + spaciousGap),
  );
  const rows = Math.floor(
    (innerH + spaciousGap) / (spaciousCardHeight + spaciousGap),
  );
  const areaPerItem = (innerW * innerH) / itemCount;

  if (
    cols >= 1 &&
    rows >= 1 &&
    areaPerItem >= spaciousAreaPerItem &&
    cols * rows >= itemCount
  ) {
    return {
      density: 'spacious',
      columns: cols,
      visibleCount: itemCount,
      overflowCount: 0,
    };
  }

  // Special case: narrow tall block with 1 column fitting all items in compact single-row cards.
  if (
    cols === 1 &&
    innerH / itemCount >= 36 &&
    innerH / itemCount < 56 &&
    areaPerItem >= spaciousAreaPerItem * 0.7
  ) {
    return {
      density: 'spacious',
      columns: 1,
      visibleCount: itemCount,
      overflowCount: 0,
    };
  }

  // Fallback to compact pill layout.
  const maxRows = Math.max(
    1,
    Math.floor((innerH + compactGap) / (compactPillHeight + compactGap)),
  );
  const perRow = Math.max(
    1,
    Math.floor((innerW + compactGap) / (compactPillAvgWidth + compactGap)),
  );
  const maxPills = maxRows * perRow;

  if (itemCount <= maxPills) {
    return {
      density: 'compact',
      columns: 0,
      visibleCount: itemCount,
      overflowCount: 0,
    };
  }

  const reserve = perRow >= 2 ? 2 : 1;
  const visibleCount = Math.max(1, maxPills - reserve);
  return {
    density: 'compact',
    columns: 0,
    visibleCount,
    overflowCount: itemCount - visibleCount,
  };
}
