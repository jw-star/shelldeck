# ShellDeck

macOS、Windows 和 Linux 上的 SSH 客户端：终端、文件和服务器监控放在一个窗口里。用 Rust 和 GPUI 写成。

[下载最新版](https://github.com/jw-star/shelldeck/releases/latest) · [快捷键](#快捷键) · [数据和安全](#数据和安全) · [已知限制](#已知限制)

![六种主题：ShellDeck 日、Catppuccin Latte、Nord、Dracula、Gruvbox、Tokyo Night](docs/themes.png)

![ShellDeck 演示：从首页连接服务器、查看日志、搜索历史命令、查看端口、结束进程、文件区跟随终端目录、按大小排序、下载文件、勾选要导出的连接](docs/demo.gif)

## 功能

**终端**
- 多标签，支持中文输入、查找和全屏，字体、字号、光标样式都能调。
- 历史命令合并服务器上的记录（bash、zsh、fish）和本标签页的命令，点一下填入，也可以直接运行。
- 网络短暂中断时最多等 5 分钟，恢复后接着用，正在运行的程序不受影响。

**文件**
- 文件列表跟随终端的 `cd`，不想跟随可以关掉。
- 拖进来就上传，文件夹里的文件最多 8 个同时传。同名文件直接覆盖。
- 双击文本文件，在单独的窗口里编辑并保存回服务器，保持原来的编码、换行符和权限。约两百种语言有语法高亮。
- 也可以用 PyCharm 等本机程序打开，保存后自动传回服务器。
- 支持排序、调整列宽、修改权限和历史文件夹。

**监控**
- 显示 CPU、内存、网络、磁盘和进程。
- 点网络看每个端口的进程、连接数和流量；点进程看命令行和环境变量，也能结束进程。

**连接**
- 分组、最近连接、一键复制 IP、多行备注，每个连接可以单独设置 SOCKS5 或 HTTP 代理。
- 所有连接、密码和设置可以导出成一个文件，在另一台电脑上导入；可以勾选导出哪些内容，还可以给文件加密码。
- 八种主题，默认跟随系统的浅色或深色。

## 安装

程序没有苹果或微软认证的签名，第一次打开需要手动放行。

**macOS 12 以上**

M 系列芯片下载 `macos-arm64.dmg`，Intel 芯片下载 `macos-intel.dmg`。不确定的话，点屏幕左上角的苹果菜单 →“关于本机”查看。

1. 打开 dmg，把 ShellDeck 拖进“应用程序”，然后打开它。
2. 看到无法验证的提示时点“完成”，不要点“移到废纸篓”。
3. 到“系统设置 → 隐私与安全性”，点 ShellDeck 旁边的“仍要打开”。

**Windows 10 以上，64 位**

1. 解压 zip，双击 `ShellDeck.exe`，不用安装。
2. 出现“Windows 已保护你的电脑”时，点“更多信息 → 仍要运行”。

**Linux，64 位（x86-64）**

支持 Ubuntu 22.04、Debian 12 和更新的系统，Fedora、Arch、openSUSE 的新版本也可以。

1. 下载 `linux-x64.AppImage`，右键 → 属性，勾选“允许作为程序执行”，或者运行 `chmod +x ShellDeck-*.AppImage`。
2. 双击打开，不用安装。

有新版本时，标题栏的齿轮上会出现小圆点，在设置里可以查看更新内容和下载。

## 快捷键

| 操作 | macOS | Windows、Linux |
| --- | --- | --- |
| 新建连接 | ⌘N | Ctrl+Shift+N |
| 打开连接管理器 | ⌘T | Ctrl+Shift+T |
| 关闭标签页或文件窗口 | ⌘W | Ctrl+Shift+W |
| 历史命令 | ⇧⌘H | Ctrl+Shift+H |
| 在终端里查找 | ⌘F | Ctrl+Shift+F |
| 终端：复制、粘贴 | ⌘C、⌘V | Ctrl+Shift+C、Ctrl+Shift+V |
| 保存文件 | ⌘S | Ctrl+S |
| 设置 | ⌘, | Ctrl+, |

<details>
<summary>全部快捷键</summary>

| 操作 | macOS | Windows、Linux |
| --- | --- | --- |
| 切换标签页 | ⌘1–⌘9、⇧⌘[、⇧⌘]、⌃Tab | Ctrl+Alt+1–9、Ctrl+Tab |
| 显示或隐藏监控栏 | ⇧⌘M | Ctrl+Shift+M |
| 显示或隐藏文件区 | ⇧⌘F | Ctrl+Shift+E |
| 显示或隐藏底栏 | ⇧⌘B | Ctrl+Shift+B |
| 终端全屏 | ⌃⌘F | F11 |
| 终端：全选、清屏 | ⌘A、⌘K | Ctrl+Shift+A、Ctrl+Shift+K |
| 终端：字号 | ⌘+、⌘−、⌘0 | Ctrl+=、Ctrl+-、Ctrl+0 |
| 文件：移动选择、连续多选 | ↑↓、⇧↑↓ | ↑↓、Shift+↑↓ |
| 文件：重命名、打开 | ↩、⌘↓ | F2、回车 |
| 文件：上一级、删除、刷新 | ⌘↑、⌘⌫、⌘R | Alt+↑、Delete、F5 |

</details>

Windows 和 Linux 上 Ctrl+C 仍然是中断命令。程序在 vim、top 等里接管鼠标时，按住 ⇧ 可以照常选中文字。

## 数据和安全

- **密码加密后存在本机**：密码、私钥口令和代理密码保存在 ShellDeck 自己的 `passwords.json` 里，只有你的系统账号能读。解密的钥匙在程序里，所以拷走数据文件夹就能在另一台电脑上用；反过来，拿到这个文件的人也能还原出密码，请不要把它发给别人。0.8.3 和更早的版本存在系统钥匙串里，第一次用到时会自动搬过来。
- **核对主机指纹**：第一次连接要你确认；以后指纹变了会拦下连接，此时还没有发送任何密码。
- **文件内容不写入硬盘**：在 ShellDeck 里编辑的文件只放在内存里。用其他程序打开时，会下载一份临时副本。
- **更新检查**：每天向 GitHub 查询一次最新版本，不发送服务器或个人信息，可以在设置里关掉。

连接、密码、设置和主机指纹保存在 `~/Library/Application Support/ShellDeck`，Windows 上是 `%APPDATA%\ShellDeck`，Linux 上是 `~/.config/ShellDeck`。

## 已知限制

- 监控和跟随终端目录只支持 Linux 服务器。
- 只能结束自己的进程、查看自己进程的环境变量和端口，其他用户的需要 root 权限。
- 超过 10 MB 的文件只能查看，不能编辑；用其他程序打开时，超过 16 MB 不会自动传回。
- 删除用的是服务器上的 `rm` 命令，只允许 SFTP 的服务器上删不了。
- 不支持 ssh-agent、跳板机、端口转发，也不读取 `~/.ssh/config`。

## 开发

```bash
cargo run
cargo test
scripts/dmg.sh           # 给这台 Mac 的芯片打包
scripts/dmg.sh x86_64    # Intel 版，先运行 rustup target add x86_64-apple-darwin
scripts/appimage.sh      # Linux 版，在 Linux 上运行
```

发布新版：改 `Cargo.toml` 的版本号，在 `docs/releases/<版本>.md` 写更新内容，提交后推送 `v<版本>` 标签。GitHub Actions 会打包 Windows、Linux 和 Mac Intel 版，各自打完就传到发布页。Apple 芯片版在本地打包，再运行 `scripts/publish.sh v<版本> target/ShellDeck-<版本>-macos-arm64.dmg` 上传。

`src/ssh/` 是连接、SFTP 和监控，`src/term/` 是终端，`src/ui/` 是界面，`src/themes/` 是配色。

## 许可证

[MIT](LICENSE)

Solarized、Catppuccin、Nord、Dracula、Gruvbox 和 Tokyo Night 的配色来自各自的同名开源项目，个别颜色为了看得清做了调整。
