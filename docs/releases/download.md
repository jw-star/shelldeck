## 下载和启动

| 系统 | 下载 |
| --- | --- |
| macOS 12 以上 | [![macOS，Apple 芯片（M 系列）](https://img.shields.io/badge/DMG-Apple%20Silicon-black?logo=apple)](https://github.com/jw-star/shelldeck/releases/download/v{{VERSION}}/ShellDeck-{{VERSION}}-macos-arm64.dmg)<br>[![macOS，Intel 芯片](https://img.shields.io/badge/DMG-Intel%20x64-0f9bd8?logo=apple)](https://github.com/jw-star/shelldeck/releases/download/v{{VERSION}}/ShellDeck-{{VERSION}}-macos-intel.dmg) |
| Windows 10 以上 | [![Windows，64 位](https://img.shields.io/badge/ZIP-x64-2d7d9a)](https://github.com/jw-star/shelldeck/releases/download/v{{VERSION}}/ShellDeck-{{VERSION}}-windows-x64.zip) |
| Linux，64 位 | [![Linux，64 位](https://img.shields.io/badge/AppImage-x64-e95420?logo=linux&logoColor=white)](https://github.com/jw-star/shelldeck/releases/download/v{{VERSION}}/ShellDeck-{{VERSION}}-linux-x64.AppImage) |

Mac 用的是哪种芯片，可以点屏幕左上角的苹果菜单 →“关于本机”查看：M 系列选 Apple Silicon，Intel 选 Intel x64。

程序没有苹果或微软认证的签名，第一次打开会被系统拦下，放行一次即可。

**macOS**

1. 双击打开 dmg，把 ShellDeck 拖到旁边的 Applications（应用程序）文件夹上，然后推出 dmg。
2. 从“应用程序”里打开 ShellDeck。看到无法验证的提示时，点“完成”，不要点“移到废纸篓”。
3. 打开“系统设置 → 隐私与安全性”，往下找到 ShellDeck 的提示，点“仍要打开”，再输入开机密码确认。

**Windows**

1. 右键压缩包，选“全部解压缩”，不用安装。
2. 双击 `ShellDeck.exe`。出现“Windows 已保护你的电脑”时，点“更多信息 → 仍要运行”。

**Linux**

1. 右键 AppImage 文件 → 属性，勾选“允许作为程序执行”，或者运行 `chmod +x ShellDeck-*.AppImage`。
2. 双击打开，不用安装。需要 Ubuntu 22.04、Debian 12 或更新的系统。

## 从旧版本更新

先退出 ShellDeck，再用新的替换旧的。连接、主机指纹、主题、设置和保存的密码都会保留。

从 0.8.3 或更早的版本更新时，第一次连接某台服务器会把它的旧密码从系统钥匙串（Windows 凭据管理器、Linux 密钥环）搬到 ShellDeck 自己的文件里，系统可能会问一次是否允许，点“允许”即可。搬过之后，旧版本读不到这个密码。

Windows 版通过了自动编译和测试，但还没有在真实桌面上完整试用过。Linux 版在虚拟桌面里试过连接、终端、文件编辑，也在 Ubuntu、Debian、Fedora、Arch 和 openSUSE 上启动过；中文输入法和高分屏缩放还没有在真机上验证。Intel 版在 M 系列 Mac 上转译运行过，还没有在真实的 Intel 电脑上试过。遇到问题欢迎提 issue。
