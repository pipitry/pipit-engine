# Giving feedback on Pipit

**We are not accepting external pull requests at this stage.**

Please use [GitHub Issues](https://github.com/pipitry/pipit-engine/issues) for
bug reports, suggestions, usage questions and non-sensitive security concerns.
Search for an existing issue first. If you find one, add any new reproduction
details there rather than opening a duplicate.

## What to include

- The crate name and version or commit, enabled features, Rust version, OS and target architecture.
- The smallest self-contained example and exact command or steps to reproduce it.
- What you expected, what happened instead and whether it happens every time.
- Relevant errors or logs, stripped of secrets, personal data and private paths.
  For native issues, include the SDL version and graphics or audio driver.
  For rendering differences, specify the adapter, shader policy, actual payload
  format and first differing pixel or case ID from [GPU parity](docs/rendering.md#metal-parity).
  Do not attach generated shader binaries.

For a question or suggestion, describe what you want to achieve and what you
have already tried. A small example is more useful than a full game project.

## Security

Issues are public. If details could put users at risk, open only a brief,
non-sensitive issue asking maintainers for a private contact channel. Do not
post exploit instructions, credentials, private assets or save data.

## 中文说明

**当前阶段暂不接受外部 PR。** 欢迎通过 [GitHub Issues](https://github.com/pipitry/pipit-engine/issues)
报告缺陷、反馈安全问题、提出使用疑问或建议。请注明包名、版本或提交、启用的特性、Rust 版本、系统与架构，
并附最小复现步骤、预期结果、实际表现和脱敏后的日志。图形问题请注明设备、后端、实际着色器格式与首个差异像素。涉及安全风险时，请先在 Issue 中请求私密联系方式，不要公开敏感细节。
