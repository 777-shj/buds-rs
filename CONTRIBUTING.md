# 参与贡献

感谢你有兴趣改进 buds-rs！

## 提交 Issue

- **Bug 反馈**：请写明 Windows 版本、耳机型号、复现步骤、期望与实际结果；能附上 `--demo` 模式或日志更好。
- **功能建议**：说明使用场景与期望行为，欢迎先开 Issue 讨论再动手。

## 提交 Pull Request

1. Fork 本仓库并创建分支：`git checkout -b feat/your-feature`
2. 保持改动聚焦、可读；新增功能请补充单元测试。
3. 本地验证：
   ```powershell
   cargo test --bins
   cargo build --release
   ```
4. 提交 PR 并描述改动内容与验证方式。

## 代码风格

- 注释使用中文（项目以中文用户为主），代码标识符使用英文。
- 协议相关常量必须注明来源（实机抓包验证），不要凭猜测添加魔数。
- 不要提交个人设备信息（MAC 地址、序列号等）。

## 许可证

提交贡献即表示你同意以 [MIT](LICENSE) 许可证发布你的贡献。
