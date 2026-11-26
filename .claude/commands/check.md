---
description: 运行全部检查（协议类型、类型、架构、界面规范、单元测试、Rust 测试、clippy、插件检查、界面测试），汇总结果
---
在项目根目录依次运行，每条都运行，不要因前一条失败而跳过后面的（`pnpm check` 是同一串，但遇到失败就停）：

1. `pnpm check:types`（生成的协议类型是否最新）
2. `pnpm typecheck`
3. `pnpm lint`（架构边界 + 界面规范）
4. `pnpm test`（vitest）
5. `pnpm test:rust`
6. `pnpm clippy`（警告视为错误）
7. `pnpm plugin:check-all`（`plugins/` 和 `plugins-external/` 下每个插件的清单、语言、规则）
8. `ONEDESK_E2E_REQUIRE_DEVHOST=1 pnpm e2e`（Playwright，经开发用的无界面主进程连真实内核；截图写到 `test-results/screenshots/`）

最后用一个表格汇总：检查项、结果（通过/失败）、失败时的前几行错误。任何一项失败都要明确写“不能提交”。不要修改代码，只报告。
