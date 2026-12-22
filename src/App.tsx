import "./App.css";

const navigation = [
  { label: "全部笔记", icon: "▤", active: true },
  { label: "企业知识", icon: "⌂", active: false },
  { label: "项目空间", icon: "◇", active: false },
  { label: "工作经验", icon: "✳", active: false },
];

function App() {
  return (
    <div className="flex min-h-screen bg-[#f7f8fa] text-slate-800">
      <aside className="flex w-64 shrink-0 flex-col border-r border-slate-200 bg-white px-4 py-5">
        <a className="mb-9 flex items-center gap-3 px-2" href="#home">
          <span className="grid size-9 place-items-center rounded-xl bg-indigo-600 text-lg font-semibold text-white">c</span>
          <span className="text-lg font-semibold tracking-tight">Contexta</span>
        </a>

        <button className="mb-7 flex h-11 items-center justify-center gap-2 rounded-lg bg-indigo-600 px-4 text-sm font-medium text-white shadow-sm transition hover:bg-indigo-700">
          <span className="text-lg leading-none">+</span> 新建笔记
        </button>

        <p className="mb-2 px-3 text-xs font-semibold tracking-wide text-slate-400">工作空间</p>
        <nav className="space-y-1" aria-label="主导航">
          {navigation.map((item) => (
            <a
              key={item.label}
              href="#notes"
              className={`flex items-center gap-3 rounded-lg px-3 py-2.5 text-sm transition ${
                item.active
                  ? "bg-indigo-50 font-medium text-indigo-700"
                  : "text-slate-600 hover:bg-slate-50 hover:text-slate-900"
              }`}
            >
              <span className="w-5 text-center text-base" aria-hidden="true">{item.icon}</span>
              {item.label}
            </a>
          ))}
        </nav>

        <div className="mt-auto rounded-xl border border-slate-200 bg-slate-50 p-4">
          <p className="text-sm font-medium text-slate-800">让知识持续生长</p>
          <p className="mt-1 text-xs leading-5 text-slate-500">记录团队知识，也沉淀自己的工作经验。</p>
        </div>
      </aside>

      <main className="min-w-0 flex-1">
        <header className="flex h-16 items-center justify-between border-b border-slate-200 bg-white px-8">
          <div className="flex h-9 w-80 items-center gap-2 rounded-lg border border-slate-200 bg-slate-50 px-3 text-sm text-slate-400">
            <span aria-hidden="true">⌕</span>
            <span>搜索笔记和知识…</span>
            <kbd className="ml-auto rounded border border-slate-200 bg-white px-1.5 py-0.5 text-[10px] text-slate-400">⌘ K</kbd>
          </div>
          <button className="grid size-9 place-items-center rounded-full bg-indigo-100 text-sm font-semibold text-indigo-700" aria-label="个人账户">J</button>
        </header>

        <section className="mx-auto max-w-5xl px-8 py-12">
          <p className="text-sm font-medium text-indigo-600">你的知识工作台</p>
          <div className="mt-2 flex flex-wrap items-end justify-between gap-4">
            <div>
              <h1 className="text-3xl font-semibold tracking-tight text-slate-900">把重要的经验，变成可复用的知识。</h1>
              <p className="mt-3 text-base text-slate-500">从一条笔记开始，慢慢构建你的知识库。</p>
            </div>
            <button className="rounded-lg bg-indigo-600 px-4 py-2.5 text-sm font-medium text-white shadow-sm transition hover:bg-indigo-700">＋ 创建第一条笔记</button>
          </div>

          <div className="mt-10 grid gap-4 sm:grid-cols-3">
            {[
              { title: "企业知识", description: "沉淀流程、规范与团队共识", icon: "⌂" },
              { title: "项目空间", description: "集中管理项目资料和决策", icon: "◇" },
              { title: "工作经验", description: "记录方法、复盘与个人心得", icon: "✳" },
            ].map((card) => (
              <button key={card.title} className="group rounded-xl border border-slate-200 bg-white p-5 text-left shadow-sm transition hover:-translate-y-0.5 hover:border-indigo-200 hover:shadow-md">
                <span className="grid size-10 place-items-center rounded-lg bg-indigo-50 text-lg text-indigo-600 transition group-hover:bg-indigo-100">{card.icon}</span>
                <span className="mt-4 block text-sm font-semibold text-slate-800">{card.title}</span>
                <span className="mt-1 block text-sm leading-5 text-slate-500">{card.description}</span>
              </button>
            ))}
          </div>

          <div className="mt-10 rounded-xl border border-dashed border-slate-300 bg-white/70 px-6 py-12 text-center">
            <span className="mx-auto grid size-12 place-items-center rounded-full bg-slate-100 text-xl text-slate-500">▤</span>
            <h2 className="mt-4 text-sm font-semibold text-slate-800">你的知识库还没有笔记</h2>
            <p className="mt-1 text-sm text-slate-500">创建一条笔记，开始积累和整理知识。</p>
          </div>
        </section>
      </main>
    </div>
  );
}

export default App;
