import assert from 'node:assert/strict';
import test from 'node:test';
import {
  computeTreemap,
  measureTileCapacity,
  type TreemapItem,
  type TreemapRect,
  type TreemapStrategy,
} from '../src/lib/treemap.ts';

function shuffle<T>(arr: readonly T[], seed: number): T[] {
  const out = arr.slice();
  let s = seed >>> 0;
  const rand = () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 0x100000000;
  };
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(rand() * (i + 1));
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
}

function assertTilingInvariants(
  rects: readonly TreemapRect[],
  width: number,
  height: number,
  expectedGap: number,
  label: string,
) {
  assert.ok(rects.length > 0, `${label}: expected non-empty rects`);

  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;

  for (const r of rects) {
    assert.ok(r.width > 0 && r.height > 0, `${label}: rect ${r.id} has non-positive size`);
    assert.equal(r.area, r.width * r.height, `${label}: rect ${r.id} area mismatch`);
    minX = Math.min(minX, r.x);
    minY = Math.min(minY, r.y);
    maxX = Math.max(maxX, r.x + r.width);
    maxY = Math.max(maxY, r.y + r.height);
  }

  assert.equal(minX, 0, `${label}: minX should be 0`);
  assert.equal(minY, 0, `${label}: minY should be 0`);
  assert.equal(maxX, width, `${label}: maxX should equal width`);
  assert.equal(maxY, height, `${label}: maxY should equal height`);

  // No overlaps and uniform gap between touching neighbors.
  for (let i = 0; i < rects.length; i++) {
    for (let j = i + 1; j < rects.length; j++) {
      const a = rects[i];
      const b = rects[j];

      const xGap = Math.max(b.x - (a.x + a.width), a.x - (b.x + b.width));
      const yGap = Math.max(b.y - (a.y + a.height), a.y - (b.y + b.height));

      const separated = xGap >= 0 || yGap >= 0;
      assert.ok(separated, `${label}: rects ${a.id} and ${b.id} overlap`);

      if (expectedGap > 0) {
        const yOverlap = Math.min(a.y + a.height, b.y + b.height) - Math.max(a.y, b.y);
        const xOverlap = Math.min(a.x + a.width, b.x + b.width) - Math.max(a.x, b.x);
        if (yOverlap > 0 && xGap >= 0) {
          assert.ok(
            xGap >= expectedGap,
            `${label}: horizontal gap between ${a.id} and ${b.id} is ${xGap} < ${expectedGap}`,
          );
        }
        if (xOverlap > 0 && yGap >= 0) {
          assert.ok(
            yGap >= expectedGap,
            `${label}: vertical gap between ${a.id} and ${b.id} is ${yGap} < ${expectedGap}`,
          );
        }
      }
    }
  }

  if (expectedGap === 0) {
    const totalArea = rects.reduce((acc, r) => acc + r.area, 0);
    assert.equal(totalArea, width * height, `${label}: zero-gap area must equal container area`);
  }
}

function assertStrictMonotonicity(rects: readonly TreemapRect[], label: string) {
  for (let i = 0; i < rects.length; i++) {
    for (let j = 0; j < rects.length; j++) {
      const a = rects[i];
      const b = rects[j];
      if (a.value > b.value) {
        assert.ok(
          a.area > b.area,
          `${label}: expected area(${a.id}=${a.value})=${a.area} > area(${b.id}=${b.value})=${b.area}`,
        );
      }
    }
  }
}

test('Invariant 1: strict area monotonicity across canvas sizes and close values', () => {
  const datasets: { name: string; values: number[] }[] = [
    { name: 'spread', values: [34, 15, 11, 8, 5, 4, 2, 1] },
    { name: 'close', values: [25, 24, 23, 12, 11, 10, 3, 2, 1, 0] },
  ];
  const sizes = [
    { width: 1224, height: 686 },
    { width: 900, height: 520 },
  ];
  const strategies: TreemapStrategy[] = ['squarify', 'binary'];

  for (const ds of datasets) {
    const items: TreemapItem[] = ds.values.map((v, idx) => ({
      id: `repo-${idx}`,
      value: v,
    }));
    for (const sz of sizes) {
      for (const strategy of strategies) {
        const label = `${strategy}:${ds.name}:${sz.width}x${sz.height}`;
        const rects = computeTreemap(items, {
          width: sz.width,
          height: sz.height,
          gap: 12,
          strategy,
        });
        assertTilingInvariants(rects, sz.width, sz.height, 12, label);
        assertStrictMonotonicity(rects, label);
        for (const r of rects) {
          assert.ok(
            r.width >= 40 && r.height >= 40,
            `${label}: rect ${r.id} too small (${r.width}x${r.height})`,
          );
        }
      }
    }
  }
});

test('Invariant 2: determinism and input order independence', () => {
  const baseItems: TreemapItem[] = [
    { id: 'repo-alpha', value: 4 },
    { id: 'repo-beta', value: 9 },
    { id: 'repo-gamma', value: 4 },
    { id: 'repo-delta', value: 15 },
    { id: 'repo-epsilon', value: 4 },
    { id: 'repo-zeta', value: 9 },
    { id: 'repo-eta', value: 1 },
  ];

  for (const strategy of ['squarify', 'binary'] as const) {
    const baseline = computeTreemap(baseItems, {
      width: 1224,
      height: 686,
      gap: 12,
      strategy,
    });

    for (let trial = 1; trial <= 20; trial++) {
      const shuffled = shuffle(baseItems, trial * 7919);
      const actual = computeTreemap(shuffled, {
        width: 1224,
        height: 686,
        gap: 12,
        strategy,
      });
      assert.deepStrictEqual(
        actual,
        baseline,
        `${strategy}: shuffle trial ${trial} produced different layout`,
      );
    }
  }
});

test('Invariant 3: seamless tiling for N = 1, 2, 3, 5, 8, 16 with gap=12 and gap=0', () => {
  const counts = [1, 2, 3, 5, 8, 16];
  const strategies: TreemapStrategy[] = ['squarify', 'binary'];

  for (const n of counts) {
    const items: TreemapItem[] = Array.from({ length: n }, (_, i) => ({
      id: `item-${String(i).padStart(2, '0')}`,
      value: (n - i) * 2,
    }));

    for (const strategy of strategies) {
      for (const gap of [12, 0]) {
        const label = `${strategy}:N=${n}:gap=${gap}`;
        const rects = computeTreemap(items, {
          width: 1224,
          height: 686,
          gap,
          strategy,
        });
        assert.equal(rects.length, n);
        assertTilingInvariants(rects, 1224, 686, gap, label);
      }
    }
  }
});

test('Edge cases and boundary defense', () => {
  assert.deepStrictEqual(computeTreemap([], { width: 800, height: 600 }), []);
  assert.deepStrictEqual(
    computeTreemap([{ id: 'a', value: 5 }], { width: 0, height: 600 }),
    [],
  );
  assert.deepStrictEqual(
    computeTreemap([{ id: 'a', value: 5 }], { width: 800, height: -10 }),
    [],
  );

  const sanitized = computeTreemap(
    [
      { id: 'neg', value: -5 },
      { id: 'nan', value: Number.NaN },
      { id: 'pos', value: 3 },
    ],
    { width: 600, height: 400, gap: 12 },
  );
  assert.equal(sanitized.length, 3);
  assertTilingInvariants(sanitized, 600, 400, 12, 'edge:sanitized');
  assert.equal(sanitized.find((r) => r.id === 'neg')?.value, 0);
  assert.equal(sanitized.find((r) => r.id === 'nan')?.value, 0);
});

test('measureTileCapacity switches between spacious and compact with overflow', () => {
  const spacious = measureTileCapacity({
    rectWidth: 640,
    rectHeight: 420,
    itemCount: 4,
  });
  assert.equal(spacious.density, 'spacious');
  assert.equal(spacious.overflowCount, 0);
  assert.equal(spacious.visibleCount, 4);

  const compactOverflow = measureTileCapacity({
    rectWidth: 320,
    rectHeight: 200,
    itemCount: 30,
  });
  assert.equal(compactOverflow.density, 'compact');
  assert.ok(compactOverflow.overflowCount > 0);
  assert.equal(
    compactOverflow.visibleCount + compactOverflow.overflowCount,
    30,
  );
});
