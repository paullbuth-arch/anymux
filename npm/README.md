# anymux

本地万能协议转接头 —— **任何工具 × 任何模型**。

```bash
npm install -g anymux
anymux          # 后台启动网关并在默认浏览器打开控制台
anymux stop     # 停止
```

这个 npm 包只是一个很薄的启动器：安装时从 GitHub Releases 下载对应平台的
`anymux` 原生可执行文件（`postinstall`），`anymux` 命令会把它拉起来。
也可以设置 `ANYMUX_BIN` 指向你自己编译的二进制。

更多说明见 [GitHub 仓库](https://github.com/paullbuth-arch/anymux)。
