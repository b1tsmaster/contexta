# Contexta 首页自适应矩形展示与通用 Treemap 布局设计文档

> **给编码 AI 的执行说明**：
> 1. 本文档是 Contexta **首页项目/基石层展示区**、**仓库/分组平铺详情页**及底层**通用自适应矩形切分算法（Treemap）**的唯一代码设计依据，对应 FigCraft 设计稿 `contexta-minimal-ui.figcraft` 中的画板 `07`、`08`、`09`、`10`。
> 2. 请严格遵守本文档定义的模块边界、接口签名、数学不变量与过滤规则。**通用算法层（`src/lib/treemap.ts`）必须保持 100% 纯函数与零业务依赖**（严禁在其中 import React、Tauri 或 Contexta 业务类型），以便后续直接复制到其他项目复用。
> 3. **无需新增第三方 npm 图表依赖**（如 `d3-hierarchy`），无需改动 Rust 后端即可闭环；路由包请统一从 `'react-router'` 导入（本项目使用的是 `react-router` v7，未安装 `react-router-dom`）。

---

## 0. 目录

1. 背景与设计目标
2. 总体模块架构与文件变更清单
3. 通用自适应矩形算法设计（`src/lib/treemap.ts`）
4. 业务数据组装与排序过滤规则（`src/lib/homeBlocks.ts`）
5. 界面与交互规范（首页 `HomePage` + 平铺详情页 `ScopeDetailPage`）
6. 多语言词条扩展清单（`src/lib/i18n.ts`）
7. 单元测试与验收清单

---

## 1. 背景与设计目标

当前 Contexta 桌面端已收敛为极简三页面架构（`/` 首页、`/doc` 所见即所得文档页、`/settings` 设置页），待办事项收纳于右上角小铃铛浮层，首页主体内容区暂留空。

本次设计要解决**「同一个项目（或基石层）下的多个知识单元与文档如何在单屏内自适应呈现」**的问题，并在需要查看全量文件时平滑衔接到平铺详情页：

1. **所有知识分组统一抽象为「矩形块」**：
   - 在**普通项目**下：**每个关联 Git 仓库**是一个矩形；**项目自身的宏观文档（项目层）**也同等视作一个普通矩形参与面积切分。
   - 在**基石层（`foundation`）**下：**个人偏好（`preferences/`）**与**通用知识库（`knowledge/`）**作为两个矩形参与同一套自适应切分。
2. **算法三大硬性不变量**：
   - **面积严格单调**：同一画布内，包含有效文档数越多的矩形，最终渲染出的真实像素面积（`width * height`）必须严格越大；同时通过单调阻尼权重保证 1~2 篇文档的小仓库也有清晰可读的保底面积。
   - **100% 确定性**：只要各仓库及其文档数量未变，无论打开多少次、无论输入数组顺序如何，每次计算出的矩形排列与像素坐标完全一致。
   - **完整平铺与四边对齐**：所有矩形加上内部固定间距（`gap`）后 100% 填满主内容画布，最外圈左、上、右、下四条边缘与画布边界实现 `0px` 误差对齐，内部相邻间距恒等，无 `1px` 锯齿错位。
3. **内部文件自适应密度与平铺详情页跳转**：
   - 单文件均摊空间宽裕时（对应设计稿 `07`），内部渲染**双行文件卡片**（文档标题 + 相对文件名/状态）；
   - 仓库或文件密集时（对应设计稿 `08`），自动收紧为**单行流式胶囊**；
   - 超出矩形高度放不下时，末尾展示 **`+N 更多文档 →`** 按钮；点击该按钮或点击矩形顶部的**标题栏**，统一跳转至**仓库/分组详情页（`/scope`，对应设计稿 `09`）**，全量平铺展示所有文档并提供仓库低频管理操作（切换存储位置、打开目录、移除关联）。

---

## 2. 总体模块架构与文件变更清单

```mermaid
flowchart LR
  subgraph Pure["1. 通用纯算法层（零业务耦合，可跨项目复用）"]
    TM["src/lib/treemap.ts\ncomputeTreemap()\nmeasureTileCapacity()"]
  end

  subgraph Domain["2. 业务数据映射层"]
    HB["src/lib/homeBlocks.ts\n拉取/过滤文档 · 稳定排序\n组装 KnowledgeBlock[]"]
  end

  subgraph Views["3. 页面与组件层"]
    HP["src/pages/HomePage.tsx\n顶栏 + 接入仓库 + ResizeObserver 画布"]
    BC["src/components/home/TreemapBlockCard.tsx\n单个自适应矩形（宽裕卡 / 紧凑胶囊 / +N 更多）"]
    SP["src/pages/ScopeDetailPage.tsx\n/scope 全量文件网格平铺 + 仓库管理"]
    DP["src/pages/DocPage.tsx\n既有 /doc 所见即所得编辑页"]
  end

  HB --> HP
  TM --> HP
  TM --> BC
  HP --> BC
  BC -- "点标题栏 / +N 更多 →" --> SP
  BC -- "点文档" --> DP
  SP -- "点文档" --> DP
```

### 文件新增与修改清单

| 操作 | 文件路径 | 职责说明 |
|---|---|---|
| **新增** | `src/lib/treemap.ts` | **通用二维空间填充矩形算法库**（零外部依赖，泛型 `<T>`，含 `computeTreemap` 与 `measureTileCapacity`）。 |
| **新增** | `src/lib/homeBlocks.ts` | 将当前选中项目（项目层自身文档 + 关联仓库）或基石层（偏好 + 通用知识）组装为统一的 `KnowledgeBlock[]`，处理 `deprecated` 与 `foundation/README.md` 过滤及文档稳定排序。 |
| **新增** | `src/components/home/TreemapBlockCard.tsx` | 渲染单个自适应矩形块：头部信息栏、双档自适应文档列表（双行卡 / 单行胶囊）、`+N 更多文档 →` 溢出入口及初始化草稿态样式。 |
| **新增** | `src/pages/ScopeDetailPage.tsx` | 路由 `/scope`：全量文档多列平铺展示页；针对 Git 仓库块在右上角提供「存储位置切换」「打开目录」「移除关联」操作；支持左上角胶囊 `← 返回` 与 `Esc` 返回首页。 |
| **新增** | `tests/treemap.test.ts` | 算法独立单元测试（放在 `src/` 之外以免影响 DOM 环境的 `tsconfig.json`，可直接用 Node 22 原生 `node --test tests/treemap.test.ts` 运行）。 |
| **修改** | `src/pages/HomePage.tsx` | 替换原虚线占位框：在 `TitleBar` 左侧紧挨 `<ProjectSwitcher />` 增加 `+ 接入仓库` 按钮；主体区接入 `ResizeObserver` + `computeTreemap` + 空项目引导态。 |
| **修改** | `src/App.tsx` | 在 `<Routes>` 中注册 `<Route path="/scope" element={<ScopeDetailPage />} />`。 |
| **修改** | `src/lib/i18n.ts` | 新增首页与平铺详情页所需的中英文双语词条。 |

---

## 3. 通用自适应矩形算法设计（`src/lib/treemap.ts`）

> **复用性要求**：本文件不得导入任何项目内其他模块。所有业务对象均通过泛型 `meta?: T` 透传。

### 3.1 完整 TypeScript 接口签名

```ts
export type TreemapStrategy = 'squarify' | 'binary';

export interface TreemapItem<T = unknown> {
  /** 唯一稳定标识符（同 value 时用于确定性排序决胜） */
  id: string;
  /** 原始非负数值（例如文件数量；内部会对负数或 NaN 钳制到 0） */
  value: number;
  /** 可选同值优先级（默认 0，数值越大越靠前，其次按 id 升序） */
  priority?: number;
  /** 透传业务负载，算法不读取其内部字段 */
  meta?: T;
}

export interface TreemapOptions {
  /** 容器总宽度（px） */
  width: number;
  /** 容器总高度（px） */
  height: number;
  /** 矩形之间的内部间距（px，默认 12；外圈四边固定为 0 以贴齐容器边缘） */
  gap?: number;
  /** 期望矩形宽高比 width / height（默认 1.35，微横向更适合排布文字标题） */
  targetRatio?: number;
  /** 空间切分策略：'squarify'（默认，长宽比最优） | 'binary'（二分平衡树，动态微调时拓扑最稳） */
  strategy?: TreemapStrategy;
  /**
   * 原始数值 → 面积权重的映射函数。
   * 默认采用严格单调阻尼幂函数：defaultDampedWeight(2.0, 0.80)
   * 若其他业务场景需要纯线性面积比例，可传入 (v) => Math.max(0.0001, v)
   */
  weightFn?: (value: number) => number;
  /** 是否执行整数像素边界吸附（默认 true） */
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
  /** 最终真实面积 width * height */
  area: number;
  meta?: T;
}

/** 构造严格单调阻尼权重函数：w(v) = base + max(0, v)^exponent */
export function createDampedWeight(base = 2.0, exponent = 0.8): (value: number) => number;

/** 核心入口：输入数据项与容器尺寸，输出平铺对齐的矩形坐标数组 */
export function computeTreemap<T = unknown>(
  items: readonly TreemapItem<T>[],
  options: TreemapOptions,
): TreemapRect<T>[];
```

### 3.2 核心算法五步流水线（精确实现规范）

#### Step 1：边界防御与全序确定性排序（保证不变量 2）

1. 若 `items.length === 0` 或 `options.width <= 0` 或 `options.height <= 0`，直接返回 `[]`。
2. 清洗每项 `safeValue = Number.isFinite(item.value) ? Math.max(0, item.value) : 0`，计算目标权重 `w = Math.max(1e-6, weightFn(safeValue))`。
3. 复制数组并按**严格全序（Strict Total Order）**排序：
   - 第 1 关键字：`safeValue` **降序**（若自定义了非单调 `weightFn`，则按 `w` 降序）；
   - 第 2 关键字：`(item.priority ?? 0)` **降序**；
   - 第 3 关键字：`item.id` 的 **UTF-16 码元字典序升序**：`a.id < b.id ? -1 : a.id > b.id ? 1 : 0`。
   - **注意**：严禁使用不带固定参数的 `String.prototype.localeCompare`（不同操作系统区域设置下排序结果可能不一致），严禁依赖输入数组原顺序。
4. **单元素特判**：若 `sorted.length === 1`，直接返回唯一矩形 `{ x: 0, y: 0, width: round ? Math.round(W) : W, height: round ? Math.round(H) : H, ... }`。

#### Step 2：严格单调阻尼权重设计（保证不变量 1 与小块保底）

默认 `weightFn = createDampedWeight(2.0, 0.8)`，即：

$$w(v) = 2.0 + \max(0, v)^{0.8}$$

- **为什么不用「线性切分后再 clamp 最小宽高」**：事后硬撑最小宽高要么破坏外边缘对齐，要么让 `1 篇` 和 `2 篇` 仓库被钳制到相同面积，违背“文件越多面积越大”。
- **数学性质**：`base = 2.0` 为每个矩形预留了标题栏与内边距的基础权重（即使刚接入、0 篇文档的初始化中仓库也有一块合法矩形）；$\alpha = 0.8$ 将 `34 : 1` 的极端悬殊比例平滑收敛至约 `6.3 : 1`，且对任意 $v_1 > v_2 \ge 0$ 严格满足 $w(v_1) > w(v_2)$。

#### Step 3：安全间距钳制与 `[W + g, H + g]` 虚拟画布变换（保证不变量 3）

为了同时实现**「外圈四边 `0px` 贴齐容器」**和**「内部任意相邻矩形间距恒为整数 $g$」**：

1. 计算安全间距 $g$（防止极端小窗口 + 超多块时 `gap` 吃光矩形尺寸）：
   - 当 `round !== false` 时，先把容器尺寸取整：$W = \text{Math.round}(\text{width})$，$H = \text{Math.round}(\text{height})$；
   - 估算单轴最大切分数 $k = \lceil \sqrt{N} \rceil$，令：
     $$g = \max\!\left(0,\; \min\!\left(\text{Math.round}(\text{gap} ?? 12),\; \left\lfloor \frac{\min(W, H)}{3k} \right\rfloor\right)\right)$$
2. 构造**无间距虚拟画布**：
   $$W_{\text{virt}} = W + g, \qquad H_{\text{virt}} = H + g$$
3. 在 $[0, 0, W_{\text{virt}}, H_{\text{virt}}]$ 上构建统一的一刀切拓扑树 `GuillotineNode`：

```ts
type GuillotineNode =
  | { kind: 'leaf'; index: number } // 对应 sorted 数组下标
  | { kind: 'split'; axis: 'x' | 'y'; children: GuillotineNode[] };
  // axis = 'x' 表示各子节点从左到右并排切分 X 轴；axis = 'y' 表示从上到下堆叠切分 Y 轴
```

#### Step 4：生成切分拓扑树（`squarify` 与 `binary` 统一输出 `GuillotineNode`）

设目标宽高比 $\phi = \max(0.2, \text{options.targetRatio} ?? 1.35)$。
根据坐标伸缩等价定理，在 $(W_{\text{virt}}, H_{\text{virt}})$ 上追求宽高比 $\phi$，等价于在缩放空间 $(W_{\text{virt}} / \phi, H_{\text{virt}})$ 上追求 `1 : 1` 正方形：

- **策略 A：`squarify`（默认）**
  对区间 `indices`（权重数组 `weights`）及当前虚拟框 `(boxW, boxH)` 递归：
  1. 若 `indices.length === 1`，返回 `{ kind: 'leaf', index: indices[0] }`。
  2. 判断条带方向：
     - 若 `boxW >= boxH * φ`（当前框偏宽）：从左侧切出一列**竖向条带**（外层切分 `axis = 'x'`，条带内部多个元素沿 `axis = 'y'` 上下堆叠）。
     - 若 `boxW < boxH * φ`（当前框偏高）：从顶部切出一行**横向条带**（外层切分 `axis = 'y'`，条带内部多个元素沿 `axis = 'x'` 左右并排）。
  3. 定义当前条带 `strip`（权重和 $S = \sum_{i \in \text{strip}} w_i$，剩余总权重 $T = \sum_{i \in \text{indices}} w_i$）的**最差长宽比畸变分 `worstScore(strip)`**：
     - 当从左侧切竖向条带（`boxW >= boxH * φ`）时，条带宽度 $sw = boxW \cdot (S / T)$，条带内第 $i$ 项高度 $rh_i = boxH \cdot (w_i / S)$：
       $$\text{score} = \max_{i \in \text{strip}} \max\!\left(\frac{sw}{\phi \cdot rh_i},\; \frac{\phi \cdot rh_i}{sw}\right)$$
     - 当从顶部切横向条带（`boxW < boxH * φ`）时，条带高度 $sh = boxH \cdot (S / T)$，条带内第 $i$ 项宽度 $rw_i = boxW \cdot (w_i / S)$：
       $$\text{score} = \max_{i \in \text{strip}} \max\!\left(\frac{rw_i}{\phi \cdot sh},\; \frac{\phi \cdot sh}{rw_i}\right)$$
  4. 从 `m = 1` 开始尝试把 `indices[m]` 加入 `strip`：只要 `worstScore(strip + next) <= worstScore(strip)`，就令 `m++`；一旦变差则停止，锁定前 `m` 项为当前条带 `stripIndices = indices.slice(0, m)`，剩余 `restIndices = indices.slice(m)`。
  5. 若 `restIndices.length === 0`，直接返回包含 `stripIndices` 各叶子的 `{ kind: 'split', axis: innerAxis, children: [...] }`；否则构造 `stripNode`（若 `m === 1` 即单个 leaf，否则为 `innerAxis` 的 split），并在扣除当前条带尺寸后的剩余虚拟框上递归生成 `restNode`，返回 `{ kind: 'split', axis: outerAxis, children: [stripNode, restNode] }`。

- **策略 B：`binary`（可选）**
  对 `indices` 及 `(boxW, boxH)` 递归：
  1. 若 `indices.length === 1`，返回 `{ kind: 'leaf', index: indices[0] }`。
  2. 在 `1 .. indices.length - 1` 中寻找切分点 `k`，使前半部分权重和 $\sum_{j < k} w_j$ 与总权重一半 $T / 2$ 的绝对差最小。
  3. 若 `boxW >= boxH * φ`，令 `axis = 'x'`，按权重比切分 `boxW` 递归左右子树；否则令 `axis = 'y'`，按权重比切分 `boxH` 递归上下子树。

#### Step 5：固定拓扑净面积校准 + 共享分割线整数吸附

由于不同长宽比矩形周长不同，从虚拟尺寸 $(vw, vh)$ 各减去 $g$ 得到真实净面积 $(vw - g)(vh - g)$ 时，细长矩形扣掉的边框面积略多于方正矩形。为确保在 `N` 较大、文件数仅差 `1`（如 `25 篇` vs `24 篇`）时真实像素面积依然**严格单调**：

1. **固定拓扑净面积迭代校准（4 次算术迭代）**：
   - 初始化虚拟分配权重 $u_i = w_i$（保持 Step 4 生成的 `tree` 拓扑固定不变，仅微调分割线比例）。
   - 循环 `iter = 0 .. 3`（当 $g > 0$ 且 $N \ge 2$ 时执行）：
     - 用当前 $u$ 沿 `tree` 自顶向下按子树权重比例分配 $[0, 0, W_{\text{virt}}, H_{\text{virt}}]$，得到每个叶子的连续虚拟框 $[vx_{i,0}, vy_{i,0}, vx_{i,1}, vy_{i,1}]$；
     - 计算连续净面积 $na_i = \max(1, vx_{i,1} - vx_{i,0} - g) \times \max(1, vy_{i,1} - vy_{i,0} - g)$；
     - 计算目标净面积 $ta_i = \left(\sum_j na_j\right) \cdot \frac{w_i}{\sum_j w_j}$；
     - 更新 $u_i \leftarrow u_i \cdot (ta_i / na_i)^{0.85}$。
2. **最终像素坐标转换（消除 1px 缝隙）**：
   - 用校准后的 $u$ 沿 `tree` 计算最终虚拟边界 $[vx_{i,0}, vy_{i,0}, vx_{i,1}, vy_{i,1}]$。
   - 若 `round !== false`：
     - `left = Math.round(vx0)`
     - `top = Math.round(vy0)`
     - `right = Math.round(vx1) - g`
     - `bottom = Math.round(vy1) - g`
     - `width = Math.max(1, right - left)`，`height = Math.max(1, bottom - top)`
   - **数学验证**：
     - 最外侧左/上边界：`round(0) = 0`；
     - 最外侧右/下边界：`round(W + g) - g = W`，`round(H + g) - g = H`；
     - 任意内部相邻边界 $X$：右块 `left = round(X)`，左块 `right = round(X) - g`，间距恒为 `round(X) - (round(X) - g) === g`！

---

### 3.3 矩形内部容量与密度档位测算器（`measureTileCapacity`）

在同一个 `src/lib/treemap.ts` 中提供通用的卡片容量测算纯函数，供 UI 组件决定渲染「双行宽裕卡」还是「单行紧凑胶囊」以及何时截断显示 `+N 更多`：

```ts
export type TileDensity = 'spacious' | 'compact';

export interface TileCapacityInput {
  /** 矩形总宽（px） */
  rectWidth: number;
  /** 矩形总高（px） */
  rectHeight: number;
  /** 待展示的子项总数 */
  itemCount: number;
  /** 矩形四边内边距（默认 16） */
  padding?: number;
  /** 顶部标题栏占用高度（含标题与内容区之间的间距，默认 40） */
  headerOffset?: number;
  /** 触发宽裕双行卡所需的单文件最小均摊面积（默认 10500 px²） */
  spaciousAreaPerItem?: number;
  /** 宽裕卡最小宽度（默认 172 px）、固定高度（默认 62 px）及网格间距（默认 9 px） */
  spaciousCardMinWidth?: number;
  spaciousCardHeight?: number;
  spaciousGap?: number;
  /** 紧凑胶囊单行高度（默认 30 px）、估算平均宽度（默认 108 px）及间距（默认 7 px） */
  compactPillHeight?: number;
  compactPillAvgWidth?: number;
  compactGap?: number;
}

export interface TileCapacityResult {
  density: TileDensity;
  /** 宽裕模式下的建议 Grid 列数（compact 模式下为 0，使用 flex-wrap） */
  columns: number;
  /** 矩形内最多直接渲染的子项数 */
  visibleCount: number;
  /** 被折叠的子项数（> 0 时末尾渲染「+N 更多文档 →」入口） */
  overflowCount: number;
}

export function measureTileCapacity(input: TileCapacityInput): TileCapacityResult;
```

**判定逻辑**：
1. 计算内容可用净宽高：`innerW = Math.max(0, rectWidth - padding * 2 - 2)`（扣 2px 边框），`innerH = Math.max(0, rectHeight - padding * 2 - headerOffset - 2)`。
2. 若 `itemCount <= 0` 或 `innerH <= 0`，返回 `{ density: 'compact', columns: 0, visibleCount: 0, overflowCount: Math.max(0, itemCount) }`。
3. **尝试宽裕档（`spacious`）**：
   - 计算可排布列数 `cols = Math.floor((innerW + spaciousGap) / (spaciousCardMinWidth + spaciousGap))`；
   - 计算可排布行数 `rows = Math.floor((innerH + spaciousGap) / (spaciousCardHeight + spaciousGap))`；
   - 计算单文件均摊面积 `areaPerItem = (innerW * innerH) / itemCount`；
   - 当 `cols >= 1 && rows >= 1 && areaPerItem >= spaciousAreaPerItem && cols * rows >= itemCount`（即宽裕双行卡能**完整放下全部文件**，不产生溢出）时，选用 `density = 'spacious'`，`columns = cols`，`visibleCount = itemCount`，`overflowCount = 0`。
   - *特例*：当宽裕列数只有 `1` 列且 `rows >= itemCount`、`innerH / itemCount < 56` 但 `>= 36` 时（例如设计稿 `07` 右下角 `292 × 184` 的 3 篇项目层文档或 `292 × 144` 的 2 篇草稿），在 `TreemapBlockCard` 中可将双行卡渲染为左右排布的紧凑单行信息卡（左标题、右 `.md` 文件名）。
4. **回退紧凑胶囊档（`compact`）**：
   - 计算最大胶囊行数 `maxRows = Math.max(1, Math.floor((innerH + compactGap) / (compactPillHeight + compactGap)))`；
   - 估算每行平均可容纳胶囊数 `perRow = Math.max(1, Math.floor((innerW + compactGap) / (compactPillAvgWidth + compactGap)))`；
   - 总容量 `maxPills = maxRows * perRow`；
   - 若 `itemCount <= maxPills`：`visibleCount = itemCount`，`overflowCount = 0`；
   - 若 `itemCount > maxPills`：需要预留最后 1~1.5 个胶囊槽位给 **`+N 更多文档 →`** 按钮，故令 `visibleCount = Math.max(1, maxPills - (perRow >= 2 ? 2 : 1))`，`overflowCount = itemCount - visibleCount`。

---

## 4. 业务数据组装与排序过滤规则（`src/lib/homeBlocks.ts`）

### 4.1 统一业务块模型 `KnowledgeBlock`

```ts
import type { DocMeta, RepoView } from './types';

export type KnowledgeBlockKind =
  | 'project_self'
  | 'repo'
  | 'foundation_preferences'
  | 'foundation_knowledge';

export interface KnowledgeBlock {
  /** 全局稳定唯一 ID，直接作为 TreemapItem.id：
   * - 项目自身文档：'project:<slug>'
   * - 关联仓库：    'repo:<repo.id>'
   * - 基石层偏好：  'foundation:preferences'
   * - 基石层知识：  'foundation:knowledge'
   */
  id: string;
  kind: KnowledgeBlockKind;
  title: string;
  /** 头部状态圆点语义：'emerald'（正常仓库） | 'blue'（项目层） | 'amber'（草稿/初始化中/基石偏好） */
  dotTone: 'emerald' | 'blue' | 'amber';
  /** 头部紧跟标题的辅助标签，如 '.contexta/' | '本地存储' | '项目层' */
  badgeText?: string;
  /** 是否整体处于草稿或后台初始化态（外框使用虚线） */
  isDraftBlock: boolean;
  /** 正在执行 RepoInit 时的实时阶段提示文案 */
  initProgressText?: string;
  /** 过滤并稳定排序后的有效文档列表 */
  docs: DocMeta[];
  /** 仅 kind === 'repo' 时携带 */
  repo?: RepoView;
  /** 点击标题栏或「+N 更多 →」跳转的目标 URL（如 '/scope?kind=repo&id=...'） */
  detailRoute: string;
}
```

### 4.2 必做的数据过滤规则（防后端旧逻辑踩坑）

调用现有 `api.listDocs(scope, target)`（底层对应 `src-tauri/src/commands/docs.rs` 的 `store.list(s, true)`）时，**前端必须执行以下两项过滤**：

1. **剔除已软废弃文档**：过滤掉所有 `doc.status === 'deprecated'` 的文档（它们既不展示，也不计入矩形面积权重 `docs.length`）。
2. **基石层剔除系统引导 `README.md` 并分组**：
   - 调用 `api.listDocs('foundation')` 后：
   - 忽略 `doc.uri === 'ctxa://foundation/README.md'`；
   - `doc.uri.startsWith('ctxa://foundation/preferences/')` 的文档归入 `foundation:preferences`（标题：`个人偏好` / `Preferences`）；
   - `doc.uri.startsWith('ctxa://foundation/knowledge/')`（以及其余非 `README.md` 文档）归入 `foundation:knowledge`（标题：`通用知识库` / `General Knowledge`）。

### 4.3 块内文档的确定性优先级排序（`sortDocsDeterministically`）

为了让每个矩形内部的文件顺序**每次打开也 100% 恒定**，且让核心概览文件始终排在第一排，对每个块内的 `DocMeta[]` 按以下全序规则排序：

1. **核心文件名优先级（升序权重越小越靠前）**：
   - 从 `doc.uri` 提取相对路径（如 `ctxa://repo/<id>/<rel>` 取 `<rel>`）：
   - `0`: `repo.md` 或 `project.md`
   - `1`: `tech-stack.md` 或 `architecture.md`
   - `2`: `features.md` 或 `roadmap.md`
   - `3`: `structure.md`
   - `4`: `glossary.md`
   - `5`: 其他所有文档（如 `knowledge/*.md`、`preferences/*.md`）
2. **同优先级下**：按 `doc.updated ?? ''` 字典序**降序**（最近更新的文档靠前）；
3. **最终决胜**：按 `doc.uri` UTF-16 码元**升序**（`a.uri < b.uri ? -1 : a.uri > b.uri ? 1 : 0`）。

### 4.4 普通项目下的块组装规则

当左上角选中具体项目 `project: ProjectView` 时：
1. 并行拉取：
   - 项目自身文档：`api.listDocs('project', project.slug)`；
   - 各关联仓库文档：`Promise.all(project.repos.map((r) => api.listDocs('repo', r.id)))`。
2. **空项目判定**（对应设计稿 `10` 场景 ③）：
   - 若 `project.repos.length === 0` 且过滤后的项目自身文档 `projectDocs.length === 0`，进入**空项目居中引导态**（不跑 Treemap，居中展示虚线框与 `+ 接入本地 Git 仓库` 主按钮）。
3. **参与切分的矩形集合**：
   - 每个关联仓库 `repo` 生成一个 `kind: 'repo'` 的 `KnowledgeBlock`（即使某新仓库刚接入、`docs.length === 0`，也要生成矩形块，依靠阻尼权重 `base = 2.0` 占据基础面积并展示初始化进度或草稿态）；
   - 当 `projectDocs.length > 0` 时，**将项目自身文档同样作为一个普通 `KnowledgeBlock`（`kind: 'project_self'`，`id: 'project:' + project.slug`，`title: project.name`，`badgeText: tr.projectLayerBadge`，`dotTone: 'blue'`）加入同一个 `blocks` 数组**，与所有仓库一起喂给 `computeTreemap`！
   - `isDraftBlock` 判定：当 `initializingRepos[repo.id]` 存在，或（`docs.length > 0` 且所有 `docs` 的 `status === 'draft'`）时设为 `true`。

---

## 5. 界面与交互规范

### 5.1 首页（`src/pages/HomePage.tsx` & `src/components/home/TreemapBlockCard.tsx`）

1. **顶部标题栏（`TitleBar`）**：
   - `left` 插槽：
     - `<ProjectSwitcher />`
     - 当 `!isFoundation && currentProject` 时，紧贴右侧（`gap-2`）渲染 **`+ 接入仓库`** 轻量按钮（样式：`rounded-[10px] border border-[#E4E7EC] bg-white px-3 py-1.5 text-[13px] font-bold text-zinc-700 hover:bg-zinc-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200`）。
     - 点击 `+ 接入仓库`：调用 `@tauri-apps/plugin-dialog` 的 `open({ directory: true, multiple: false })`，选中目录后调用 `api.addRepo(selected, currentProject.slug)`，随后触发 `refreshProjects()` 与重新拉取当前视图文档。
   - `right` 插槽：保持现有的 `<TodoBell />` + 设置齿轮按钮不变。

2. **自适应画布容器（`ResizeObserver`）**：
   - `<main>` 设置为 `flex-1 overflow-hidden px-7 pb-6 pt-5`（无页面级滚动条，满屏平铺）。
   - 内部放置 `<div ref={canvasRef} className="relative h-full w-full">`，通过 `ResizeObserver` 实时监听 `contentRect.width` 与 `contentRect.height`。
   - 当 `width > 0 && height > 0 && blocks.length > 0` 时，调用：
     ```ts
     const rects = computeTreemap(
       blocks.map((b) => ({ id: b.id, value: b.docs.length, meta: b })),
       { width: canvasSize.width, height: canvasSize.height, gap: 12, targetRatio: 1.35 },
     );
     ```
   - 每个 `rect` 使用绝对定位 `style={{ left: rect.x, top: rect.y, width: rect.width, height: rect.height }}` 渲染 `<TreemapBlockCard rect={rect} />`。

3. **单个矩形卡片（`TreemapBlockCard`）交互与视觉细节**：
   - **容器外观**：
     - 常规块：`rounded-[12px] border border-[#E2E6EC] bg-[#F8F9FB]/90 dark:border-slate-800 dark:bg-slate-900/70`（使用轻微透明度以优雅兼容暖纸色 `#F6F3EE` 及用户自定义窗口背景色）；
     - 草稿 / 初始化中块：`border-dashed border-[#93C5FD] bg-[#F8FAFC]/90 dark:border-blue-800/70`；
     - 基石层「个人偏好」块：可使用温和琥珀色点缀 `border-[#FDE68A] bg-[#FFFBEB]/80 dark:border-amber-900/60 dark:bg-amber-950/25`。
   - **头部栏（点击整条头部栏跳转 `block.detailRoute`）**：
     - 鼠标悬浮头部时标题轻微变蓝或显示右箭头提示可进入详情页；
     - 左侧：状态圆点（`8×8`）+ 块标题（`14px~15px Bold`，超长 `truncate`）+ `badgeText` 小标签（如 `.contexta/` 用 `Consolas` 字体，`本地存储` / `项目层`）；
     - 右侧：篇数胶囊（如 `14 篇文件`；若处于 `initProgressText` 初始化中则展示 `初始化中…` 动画胶囊；若全为草稿则展示琥珀色 `N 篇 · 草稿`）。
   - **内部文档渲染（调用 `measureTileCapacity`）**：
     - **点击任意文档项**：执行 `navigate('/doc?uri=' + encodeURIComponent(doc.uri))`；
     - **宽裕档（`spacious`）**：使用 CSS Grid `gridTemplateColumns: repeat(${cap.columns}, minmax(0, 1fr))` 渲染双行白底卡片（第 1 行：文档标题 `13px Bold` + 状态小蓝点；第 2 行：`Consolas 11px` 显示去掉前缀后的相对文件名如 `repo.md` 或 `tauri-ipc.md`）；若为窄高小块（1 列且单卡可用高度 `< 56px`），自动切换为左标题、右文件名的单行卡片；
     - **紧凑档（`compact`）**：使用 `flex flex-wrap gap-[7px] content-start overflow-hidden` 渲染单行白底胶囊（`rounded-[7px] px-2.5 py-1.5 text-[12px]`）；核心首篇文档（`repo.md` / `project.md`）字体加粗突出；`doc.status === 'draft'` 的胶囊采用虚线边框；
     - **溢出入口**：当 `cap.overflowCount > 0` 时，紧跟在最后一个可见胶囊后渲染蓝色高亮胶囊 **`+{cap.overflowCount} 更多文档 →`**（`bg-[#EFF6FF] border-[#BFDBFE] text-[#1D4ED8] font-bold`），点击执行 `navigate(block.detailRoute)`。

4. **实时事件刷新**：
   - 继续监听 `window.addEventListener('contexta:reload-view', ...)` 以及 Zustand `projects` 变化，当外部 MCP Agent 新增/修改文档或用户在待办铃铛确认移入基石层后，首页矩形大小与内部卡片自动无感刷新。

---

### 5.2 仓库/分组平铺详情页（`src/pages/ScopeDetailPage.tsx`，路由 `/scope`）

对应 FigCraft 设计稿 `09 · 仓库详情页（全量文件平铺）`，统一承接三种块的平铺查看：

1. **查询参数约定**：
   - 关联仓库：`/scope?kind=repo&id=<repoId>&project=<projectSlug>`
   - 项目自身文档：`/scope?kind=project&slug=<projectSlug>`
   - 基石层分组：`/scope?kind=foundation&group=preferences` 或 `group=knowledge`

2. **顶部标题栏（`TitleBar`）**：
   - `left` 插槽：
     - **胶囊返回按钮 `← 返回`**（与 `SettingsPage.tsx` 保持一致，点击 `navigate('/')`）；
     - 竖向细分隔线 `h-[18px] w-px bg-[#E4E7EC] dark:bg-slate-700`；
     - 状态圆点 + 仓库/分组名称（`15px Bold`）+ `全部 N 篇文件` 胶囊；
     - 若 `kind === 'repo'`，右侧以 `Consolas 11.5px text-slate-400 truncate` 展示仓库本地路径 `repo.path`（若 `!repo.exists` 则标红提示路径不存在）。
   - `right` 插槽（仅 `kind === 'repo'` 时显示低频仓库管理按钮组）：
     1. **存储位置一键切换按钮**：显示 `存储位置：.contexta/` 或 `存储位置：本地`，点击后调用 `api.moveRepoStorage(repo.id, repo.storage === 'in_repo' ? 'local' : 'in_repo')`（切换期间按钮置 `disabled` 防抖），完成后刷新 `projects` store 与文档列表；
     2. **打开目录按钮**：点击调用 `api.revealPath(repo.path)`；
     3. **移除关联按钮**（当 URL 带有非空 `project` 参数时展示）：点击调用 `api.detachRepo(projectSlug, repo.id)`，刷新 `projects` store 后自动 `navigate('/')` 返回首页。

3. **键盘快捷键与事件同步**：
   - 监听 `Escape` 键按下时自动 `navigate('/')`；
   - 监听 `contexta:reload-view` 事件实时刷新平铺文档列表。

4. **主体区全量文件平铺网格**：
   - 容器：`flex-1 overflow-y-auto px-7 py-6`；
   - 网格：`grid grid-cols-[repeat(auto-fill,minmax(225px,1fr))] gap-3.5`（在 `1280px` 默认窗口宽度下刚好呈现规整的 **5 列平铺卡片**，窗口拉大时自动扩展列数）；
   - 每张平铺文件卡（固定舒适高度 `min-h-[78px]`，可点击跳转 `/doc?uri=...`）：
     - 第 1 行：文档 `title`（`13px Bold`，最多两行 `line-clamp-1`）+ 状态点（草稿显示虚线边框与 `草稿` 小标）；
     - 第 2 行：相对路径（如 `repo.md`、`knowledge/tauri-ipc.md`，`Consolas 11px`）；若文档有 `summary` 则鼠标悬浮 `title` 属性可查看完整摘要（或双行展示摘要）。

---

## 6. 多语言词条扩展清单（`src/lib/i18n.ts`）

在 `src/lib/i18n.ts` 的 `zh` 与 `en` 对象中补充以下键值（保留原有全部键值以保证向后兼容）：

| Key | `zh`（简体中文） | `en`（English） |
|---|---|---|
| `addRepo` | `'接入仓库'` | `'Add Repo'` |
| `addFirstRepo` | `'接入本地 Git 仓库'` | `'Add Local Git Repository'` |
| `emptyProjectTitle` | `'尚未关联任何 Git 仓库'` | `'No Git repositories linked yet'` |
| `emptyProjectSub` | `'接入后本地小模型将自动扫描并生成仓库知识草稿'` | `'Local model will scan and draft repository docs automatically'` |
| `selectRepoDialogTitle` | `'选择 Git 仓库目录'` | `'Select Git Repository Folder'` |
| `projectLayerBadge` | `'项目层'` | `'Project'` |
| `storageInRepoShort` | `'.contexta/'` | `'.contexta/'` |
| `storageLocalShort` | `'本地存储'` | `'Local'` |
| `docCountUnit` | `'篇文件'` | `'docs'` |
| `docCountShort` | `'篇'` | `'docs'` |
| `allDocsCount` | `'全部 {n} 篇文件'` | `'All {n} docs'` |
| `draftSuffix` | `'草稿'` | `'Draft'` |
| `initializingRepo` | `'正在生成初稿…'` | `'Drafting…'` |
| `moreDocs` | `'+{n} 更多文档 →'` | `'+{n} more →'` |
| `foundationPrefsTitle` | `'个人偏好'` | `'Preferences'` |
| `foundationKnowledgeTitle` | `'通用知识库'` | `'General Knowledge'` |
| `emptyBlockHint` | `'暂无文档'` | `'No documents yet'` |
| `storageLocationLabel` | `'存储位置：'` | `'Storage: '` |
| `detachRepo` | `'移除关联'` | `'Unlink'` |
| `repoPathMissing` | `'本地路径不存在'` | `'Path missing'` |

---

## 7. 单元测试与验收清单

### 7.1 算法单元测试（`tests/treemap.test.ts`）

> **注意**：当前 `tsconfig.json` 的 `include` 仅包含 `["src"]` 且未安装 `@types/node`。请将测试文件建在项目根目录 `tests/treemap.test.ts`，仅使用纯 JS/TS 断言或 Node 内置模块，通过 `node --test tests/treemap.test.ts` 直接运行（本机环境为 Node v22+，原生支持直接执行 `.ts` 测试）。

测试必须覆盖以下 **5 组核心断言**：

1. **不变量 1（严格面积单调性）测试**：
   - 在 `1224 × 686` 与最小窗口 `900 × 520` 两种尺寸、`gap = 12` 下，测试 `[34, 15, 11, 8, 5, 4, 2, 1]` 以及连续接近值 `[25, 24, 23, 12, 11, 10, 3, 2, 1, 0]`：
   - 断言：对任意两项 `A, B`，只要 `A.value > B.value`，必有 `rect(A).area > rect(B).area`（且所有矩形 `width >= 40`、`height >= 40`）。
2. **不变量 2（全序确定性与输入顺序无关性）测试**：
   - 构造含相同 `value` 的输入（例如 3 个仓库都是 `4 篇`、2 个仓库都是 `9 篇`），对输入数组做 20 次随机洗牌（Fisher-Yates shuffle）后分别调用 `computeTreemap`；
   - 断言：20 次输出的 `TreemapRect[]` 序列及每个元素的 `(id, x, y, width, height)` `deepStrictEqual` 100% 恒等。
3. **不变量 3（完整平铺、四边 `0px` 贴齐与无重叠恒等间距）测试**：
   - 对 `N = 1, 2, 3, 5, 8, 16` 分别断言：
     - 外边界：`min(x) === 0`、`min(y) === 0`、`max(x + width) === W`、`max(y + height) === H`；
     - 无重叠：任意两矩形 `i !== j` 在 X 轴或 Y 轴上严格分离，且相邻共享分割线之间的像素距离精确等于 `effectiveGap`；
     - 面积守恒（当 `gap = 0` 时）：`sum(rect.area) === W * H`。
4. **双策略兼容测试**：
   - `strategy: 'squarify'` 与 `strategy: 'binary'` 均通过上述全部边界与不变量断言。
5. **边界异常防御测试**：
   - 空数组 `[]`、`width = 0`、负 `value`、`NaN` 均优雅处理不抛异常。

### 7.2 工程构建与交互验收标准

编码完成后，依次执行以下命令并确认全部通过：

```powershell
node --test tests/treemap.test.ts
npm run build
cargo test -p contexta-core
```

**界面手工验收清单**：
- [ ] 打开首页（有多个仓库的项目）：项目层文档与各关联仓库均以矩形平铺占满主画布，四周边缘与顶栏左右边距对齐，文件数多的矩形肉眼与像素面积均更大。
- [ ] 切换至其他项目再切回，或重启应用：所有矩形位置、大小及矩形内部文档排序无任何抖动或变化。
- [ ] 拖拽缩放/最大化应用窗口：矩形布局与内部双行卡/单行胶囊密度实时平滑重算，不出现页面级滚动条或文字半截裁切。
- [ ] 点击溢出矩形的 `+N 更多文档 →` 或点击任意矩形顶部标题栏：进入 `/scope` 平铺详情页，文档按多列网格完整展示；按 `Esc` 或点 `← 返回` 回到首页。
- [ ] 在仓库平铺详情页右上角点击「存储位置」可正常在 `.contexta/` 与 `本地存储` 间迁移；点击任意文件卡片可进入 `/doc` 所见即所得编辑页，按 `Esc` 自动保存并返回。
- [ ] 在设置页切换「浅色 / 深色 / 暖纸色 / 自定义窗口颜色」及「简体中文 / English」：首页矩形与平铺详情页配色、对比度和文案均正常生效。
