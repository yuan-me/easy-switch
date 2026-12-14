# 第三方代码

## CodexPlusPlus 原生 Fast 模块

`crates/core/assets/native-fast-unlock.js` 基于 CodexPlusPlus 贡献者的 [00a1355 版本](https://github.com/BigPizzaV3/CodexPlusPlus/blob/00a1355850cec86d606cf09331cfbc5c66d6512d/assets/inject/native-fast-unlock.js)，采用 [GNU AGPL v3](CodexPlusPlus-LICENSE.txt)。其中内嵌的 tokenizer 保留 MIT 声明。

Easy Switch 的修改包括限定本机 API 身份、发现客户端模块，以及适配 Codex 26.1103 拆分后的 Rspack 模块。2026-12-14 参考 [CodexPlusPlus 的 Rspack 适配](https://github.com/BigPizzaV3/CodexPlusPlus/blob/8d5a88dc1f05a82a47945619ebfa6f64f2dc0c33/assets/inject/native-fast-rspack.js) 和 [同源脚本加载逻辑](https://github.com/BigPizzaV3/CodexPlusPlus/blob/8d5a88dc1f05a82a47945619ebfa6f64f2dc0c33/crates/codex-plus-core/src/bridge/native_fast.rs)，在上述脚本和 `crates/core/src/native_fast.rs` 中适配了按模块 ID 注册、重复加载和排队路径匹配。脚本随程序分发，不在运行时下载代码。

同目录的原生 Fast 测试来自上游并作了适配，继续采用相同许可证。未打包的 Codex++ 菜单和设置不在测试范围内；Easy Switch 自身的设置由本项目测试覆盖。

Easy Switch 从 1.4.0 起采用 AGPL-3.0。发行标签中的源码、锁文件与构建脚本对应同版本程序；其他依赖继续遵循各自许可证。
