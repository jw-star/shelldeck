# ShellDeck

macOS（Apple Silicon）和 Windows 上的 SSH 客户端：多标签终端、SFTP 文件区、服务器监控放在一个窗口里。用 Rust 和 GPUI 写成。

![ShellDeck 演示：连接服务器、查看日志、搜索历史命令、查看端口、结束进程、下载文件](docs/demo.gif)

从 [Releases](https://github.com/jw-star/shelldeck/releases) 下载安装包，或者按下面的步骤自己编译。

## 构建和运行

需要 Rust 1.101 以上。

macOS 上还需要 Xcode 命令行工具：

```bash
scripts/bundle.sh          # 生成 target/ShellDeck.app
open target/ShellDeck.app
```

Windows 10 以上，还需要 Visual Studio 生成工具里的“使用 C++ 的桌面开发”：

```powershell
powershell -ExecutionPolicy Bypass -File scripts\bundle.ps1   # 生成 target\ShellDeck-版本号-windows.zip
```

压缩包里只有一个 `ShellDeck.exe`，解压后直接运行，不用安装运行库。

没有 Windows 电脑也能拿到程序：每次推送到 `main`，GitHub Actions 都会编译一份。在仓库的 Actions 页面打开最近一次 Windows 运行，从底部的 Artifacts 下载 `ShellDeck-windows`（需要登录 GitHub）。

开发时可以直接运行，也可以带上地址跳过连接管理器：

```bash
cargo run
cargo run -- user@host:22 -i ~/.ssh/id_ed25519
```

## 使用

| 操作 | macOS | Windows |
| --- | --- | --- |
| 新建连接 | ⌘N | Ctrl+Shift+N |
| 打开连接管理器 | ⌘T | Ctrl+Shift+T |
| 切换标签页 | ⌘1–⌘9、⇧⌘[、⇧⌘]、⌃Tab | Ctrl+Alt+1–9、Ctrl+Tab |
| 关闭标签页 | ⌘W | Ctrl+Shift+W |
| 显示或隐藏监控栏 | ⇧⌘M | Ctrl+Shift+M |
| 显示或隐藏文件区 | ⇧⌘F | Ctrl+Shift+E |
| 显示或隐藏底栏 | ⇧⌘B | Ctrl+Shift+B |
| 历史命令 | ⇧⌘H | Ctrl+Shift+H |
| 在终端里查找 | ⌘F | Ctrl+Shift+F |
| 终端全屏 | ⌃⌘F | F11 |
| 终端：复制、粘贴 | ⌘C、⌘V | Ctrl+Shift+C、Ctrl+Shift+V |
| 终端：全选、清屏 | ⌘A、⌘K | Ctrl+Shift+A、Ctrl+Shift+K |
| 终端：字号 | ⌘+、⌘−、⌘0 | Ctrl+=、Ctrl+-、Ctrl+0 |
| 文件：重命名、打开 | ↩、⌘↓ | F2、回车 |
| 文件：上一级、删除、刷新 | ⌘↑、⌘⌫、⌘R | Alt+↑、Delete、F5 |

Windows 上 Ctrl 加字母留给终端里的程序，Ctrl+C 仍然是中断命令。

双击连接即可登录。双击远程文件会下载到“下载”文件夹；把访达或资源管理器里的文件拖进文件列表就是上传。上传和下载遇到同名文件都直接覆盖，同名文件夹会合并。同一个文件夹里只有大小写不同的文件，下载时后一个会加上编号，免得互相覆盖。Windows 不允许的文件名字符会换成下划线。“上传”左边的图标在传输时闪烁，点开可以看进度和记录；没看过的结果里，全部成功是绿色，有失败是红色。

每个连接可以单独设置代理，支持 SOCKS5 和 HTTP。域名交给代理解析，主机指纹仍按服务器自己的地址核对。用域名经代理连接时，本机不知道服务器的 IP，监控栏改为显示域名。

终端下方的底栏可以输入整条命令，回车发送。右边依次是历史命令、查找、隐藏底栏、隐藏文件区和全屏。全屏时会收起监控栏和文件区，退出后恢复。

历史弹窗合并了服务器上的历史文件（bash、zsh、fish）和本标签页里运行过的命令，最新的在最下面。点命令或按回车会填入底栏，⌘回车（Windows 上是 Ctrl+回车）或三角按钮直接运行。多行命令放不进底栏，会填到终端里。本标签页的命令只留在内存里；密码不会回显到屏幕上，也就不会被记下来。

查找从最新的输出往上找，回车是上一处，⇧回车是下一处。全小写时不区分大小写，带大写字母时区分。

监控栏顶部显示实际连接的服务器 IP，点一下就复制；点旁边的眼睛可以隐藏，对所有标签页生效。

点监控栏里的网络卡片，可以看每个监听端口的进程、IP 数、连接数和上下行速度，点表头排序，按 Esc 回到终端。点进程列表可以看全部进程的用户、内存、CPU、命令行和程序位置。

两个列表里，点行尾的按钮或用右键菜单可以结束进程，都会先确认。“结束”是请进程自行退出（SIGTERM），“强制结束”是立即终止（SIGKILL）。发送前会核对进程名，避免 PID 已经换成别的进程。1 号进程和内核线程不能结束。

文件区“新建文件夹”左边是历史文件夹，按服务器分开记录最近打开的 50 个，可以跳转、复制路径或清空列表。

标签栏右侧的调色板图标可以切换主题，界面和终端配色一起换，立即生效并记住。默认跟随系统的浅色或深色，也可以固定用一种：浅色有 ShellDeck 日、Solarized 亮、Catppuccin Latte，深色有 ShellDeck 夜、Nord、Dracula、Gruvbox、Tokyo Night。

程序在 vim、top 等里接管鼠标时，按住 ⇧ 可以照常选中文字。

## 数据放在哪里

下面是 macOS 上的位置。Windows 上文件在 `%APPDATA%\ShellDeck`，密码在凭据管理器里。

- `~/Library/Application Support/ShellDeck/connections.json`：连接和分组，不含密码。
- `~/Library/Application Support/ShellDeck/folders.json`：每台服务器打开过的文件夹。
- `~/Library/Application Support/ShellDeck/settings.json`：选择的主题。
- `~/Library/Application Support/ShellDeck/known_hosts`：确认过的主机指纹。
- 系统钥匙串，服务名 `ShellDeck`：密码、私钥口令和代理密码，只在你填写或勾选“记住”后保存。

主机指纹与记录不符时连接会被拦下，此时还没有发送任何密码。核实之后可以删除旧记录，再重新确认。

更换某个连接的主机、端口、用户或私钥时，原来保存的密码会一并清除，避免发给别的服务器。

## 已知限制

- 监控读取 `/proc`，只支持 Linux 服务器。
- 端口明细来自服务器上的 `ss` 命令，只含 TCP。不是 root 时，看不到其他用户的进程。Docker 用 iptables 转发的端口，连接数可能显示为 0。
- 不支持 ssh-agent、跳板机、端口转发，也不读取 `~/.ssh/config`。
- `bundle.sh` 默认用临时签名。重新编译后，系统会把它当成新程序，第一次读钥匙串时会再问一次。设置 `SHELLDECK_SIGN_IDENTITY` 为你的签名身份可以避免。

## 代码结构

- `src/ssh/`：连接、指纹、终端通道、SFTP、监控。跑在 tokio 上，用 channel 和界面通信。
- `src/term/`：终端模拟（alacritty_terminal）和绘制。大量输出按 8 毫秒或 512 KB 合并刷新。
- `src/ui/`：窗口、连接管理器、会话页、文件区、监控栏。
- `src/themes/`：各个主题的配色，在 `looks.rs` 里添加新主题。测试会检查文字对比度。
- `src/shortcuts.rs`：两个系统各自的快捷键和用语。
- `scripts/icon.swift`、`scripts/icon.sh`：绘制应用图标，再转成 Windows 用的格式。

```bash
cargo test
SHELLDECK_KEYCHAIN_SERVICE=ShellDeckTest cargo test --test keychain -- --ignored
```

`tests/ssh.rs` 会在本机随机端口启动系统自带的 `sshd`，只在 macOS 和 Linux 上运行。

## 许可证

[MIT](LICENSE)

Solarized、Catppuccin、Nord、Dracula、Gruvbox 和 Tokyo Night 的配色来自各自的同名开源项目，个别颜色为了看得清做了调整。
