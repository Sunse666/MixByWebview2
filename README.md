# Mix

基于 Tauri 2 + WebView2 的 Chromium 内核浏览器

## 快速开始

1. 解压 `Mix-0.4.0-release.zip`（`dist/` 里按版本号命名）到任意目录
2. 双击 `mix.exe`
3. 首次启动会在同目录生成 `UserData/`、`crx/`、`gecko-extensions/`、`javascript/`

程序目录不可写时（例如放在 `Program Files` 下），`UserData/`、`crx/`、`gecko-extensions/` 与 `javascript/` 会整体回落到 `%LOCALAPPDATA%\Mix`。

## 目录结构

```
Mix/
├── mix.exe
├── UserData/
│   ├── settings.json   设置
│   ├── history.json    历史
│   ├── bookmarks.json  书签
│   ├── favicons.json   网站图标映射
│   ├── favicons/       图标本地缓存
│   ├── session.json    上次的窗口与标签
│   ├── theme.json      主题
│   ├── custom.css      自定义样式
│   ├── downloads.json  下载记录（无痕下载不写入）
│   ├── permissions.json 站点权限决定
│   ├── zoom.json       按站点缩放
│   └── logs/mix.log    运行日志
├── crx/                扩展文件夹（Chrome 构建，给 WebView2）
├── gecko-extensions/   Gecko 视图的扩展文件夹（Firefox 构建）
└── javascript/         用户脚本
```

**备份**：设置 → 备份 → 导出配置，把 `UserData/` 里除 `profile/`（WebView2 登录态与缓存）、`profile-ui/`（工具栏与浮层的 WebView2 配置）、`logs/`、`diag/`（诊断包）、`downloads/`（已下载文件）和 `extensions/`（扩展解包缓存）之外的文件打包——包含设置、历史、书签、会话、主题、自定义样式、图标、站点权限、缩放和下载记录——同时带上 `crx/`（扩展）、`gecko-extensions/`（Gecko 视图的扩展）和 `javascript/`（用户脚本），拷到新机器就能还原。

## 功能

**浏览**
- 多标签 / 多窗口 / 无痕模式
- 标签分组（Ctrl+Shift+G）、固定标签、撤销关闭（Ctrl+Shift+T）
- 标签搜索（Ctrl+Shift+A）、悬停预览卡片（默认关闭，设置 → 外观 可打开卡片与缩略图）
- 后台标签挂起（省内存）与冻结，白名单域名不挂起
- 侧边栏（书签 / 下载 / 历史 / 标签页，可放左或右，面板可开关并拖动排序）
- 会话恢复、全屏、页内查找

**数据**
- 历史：分组、搜索建议、按站点筛选、图标持久化
- 书签：文件夹分类、双击改名、拖拽排序；设置 → 书签可合并 Chrome / Edge / Firefox 导出的 HTML 书签（按 URL 去重，嵌套文件夹展平为 `父 / 子`，只保留 http/https 链接）
- 下载：列表、打开；保存位置可在 设置 → 浏览 → 下载目录 更改

**扩展**
- 把解压好的扩展文件夹放进 `crx/`
- 扩展页可查看 WebView2 真实的加载状态、启用/停用
- Windows 上可在标题栏打开「Gecko 视图」：用本机的 Firefox ESR 运行时显示网页；Firefox 构建的扩展放进 `gecko-extensions/`（与 `crx/` 里同名的 Chrome 构建按文件夹名配对，扩展页两边互相显示对方的状态）

**界面**
- 内部页面：新标签页、历史、书签、下载、扩展、设置、用户脚本
- 命令面板：Ctrl+Shift+P（搜索动作与历史站点）
- 主题：9 个颜色 + 圆角/字号，支持实时预览与导入导出
- 页内翻译：点工具栏的「文」原地替换正文，再点一次还原原文（失败会在右上角提示）；右键「翻译选中内容」在页内气泡显示译文，不再跳转第三方翻译页；目标语言、回退开关和总是翻译的站点列表都在 设置 → 浏览
- 中英双语（设置 → 语言）

**系统**
- 注册为默认浏览器
- 配置备份/恢复、自定义样式、自定义搜索引擎

## 默认快捷键

| 按键 | 动作 |
|---|---|
| Ctrl+T / Ctrl+W | 新建 / 关闭标签 |
| Ctrl+N / Ctrl+Shift+N | 新建窗口 / 无痕窗口 |
| Ctrl+Shift+T | 恢复关闭的标签 |
| Ctrl+Tab / Ctrl+Shift+Tab | 切换标签 |
| Ctrl+L | 聚焦地址栏 |
| Ctrl+R / F5 | 刷新 |
| Ctrl+D | 收藏 |
| Ctrl+J | 下载 |
| Ctrl+= / Ctrl+- / Ctrl+0 | 放大 / 缩小 / 重置 |
| Ctrl+F | 页内查找 |
| F11 / F12 | 全屏 / 开发者工具 |
| Ctrl+Shift+P | 命令面板 |
| Ctrl+Shift+A | 标签页搜索 |
| Ctrl+Shift+G | 加入分组 / 移出分组 |

## 鼠标手势

按住**右键**划动，松开执行。默认映射：

| 手势 | 动作 |
|---|---|
| ← / → | 后退 / 前进 |
| ↑ / ↓ | 滚动到顶 / 到底 |
| ↑↓ | 刷新 |
| ↓↑ | 恢复关闭的标签 |
| ←→ / →← | 下一个 / 上一个标签 |
| ↑→ | 新建标签 |
| ↓← | 关闭标签 |
| ↑← | 收藏 |
| ↓→ | 下载 |

**设置 → 鼠标手势** 可改颜色、线宽、阈值、每个手势的动作、以及禁用域名。改完对新打开的页面生效。

## 超级拖拽

按住**链接 / 图片 / 选中文字**拖出去，按方向执行：

| 方向 | 默认动作 |
|---|---|
| ← | 在新标签中打开 |
| → | 搜索文本 |
| ↑ | 复制到剪贴板 |
| ↓ | 下载目标 |

## 右键菜单

菜单按点击的上下文分组，键位标在右侧（返回 / 前进为 `Alt+←` / `Alt+→`，书签 `Ctrl+D`，打印 `Ctrl+P`，源代码 `Ctrl+U`）：

| 分组 | 项 |
| --- | --- |
| 链接 | 在新标签中打开、复制链接地址 |
| 图片 | 在新标签中打开、复制图片地址、另存为（存图片本身）、用 Google 搜索这张图片 |
| 选中文字 | 复制、翻译选中内容 |
| 页面 | 返回、前进、重新加载、添加书签、打印、另存为（存页面文档）、翻译本页、在阅读模式下打开、为此页面创建二维码、查看网页源代码、检查 |

**另存为**：保存的是当前页面渲染后的文档，不是服务器返回的原始 HTML——对客户端渲染的页面，后者几乎是空的。所以存下来的文件不含外链样式和脚本，用浏览器打开会缺样式。

**阅读模式**：在页面里按「正文文字多、链接占比低」挑出主体，去掉导航和侧栏，按 34em 行宽重排。**这是启发式的**：新闻、博客、文档站通常准确，交互密集的页面可能抓错区域。

**会向外发请求的两项**：翻译把正文发给 `cn.bing.com`（Microsoft 翻译），主引擎没翻出来的部分依次回退到 `translate.googleapis.com`（Google 翻译）和 `api.mymemory.translated.net`（MyMemory，可在 设置 → 浏览 关闭回退）；「用 Google 搜索这张图片」把图片地址发给 Google。其余各项都在本机完成。

## 扩展与用户脚本

**扩展**：解压后的文件夹放进 `crx/`，扩展页会显示。支持 MV3。

**Gecko 视图里的扩展（仅 Windows）**：标题栏标签列表旁的按钮打开 Gecko 视图，它把本机的 Firefox ESR 运行时嵌进 Mix 显示网页（一个 Gecko 视图可开多个标签页，页面的弹窗、扩展 `tabs.create` 新建的标签都会出现在 Mix 标签栏里），Mix 不附带运行时——设置页的「Gecko 视图」一节填「Firefox ESR 目录」（留空则找程序旁的 `gecko/` 目录和环境变量 `MIX_GECKO_RUNTIME`）。Firefox 构建的扩展放进程序旁的 `gecko-extensions/`（一个扩展一个文件夹，里面要有 `manifest.json`），和 `crx/` 里同名的 Chrome 构建按文件夹名配对：`crx/BewlyCat` 给 WebView2，`gecko-extensions/BewlyCat` 给 Gecko 视图，扩展页每张卡会显示另一个引擎里的状态（已加载 / 未安装等）。`gecko-extensions/` 里的文件夹在视图打开时加载；也可以用扩展页的「添加未打包的扩展」从别处添加（路径记在 `UserData/gecko/extensions.json`，视图开着时添加的立即加载）。每条显示已加载、已加载但未运行、无法加载（附运行时的原话，放错成 Chrome 构建——manifest 带 `background.service_worker`——会在这里被指出并跳过）、目录不存在、视图打开时加载。移除只从列表里删掉（`gecko-extensions/` 里的则删文件夹），视图重新打开后才不再加载。

**用户脚本**：`javascript/` 里放 `*.user.js`，支持 `@name` / `@description` / `@version`（卡片显示）/ `@include` / `@exclude` / `@match`（端口不参与比较，`https://example.com/*` 也匹配 `https://example.com:8443/`）/ `@run-at`（`document-start` / `document-end` / `document-idle`）/ `@noframes`（不在子框架执行）。用户脚本页可新建、编辑、启用/停用或删除；脚本通过 `GM_registerMenuCommand` 注册的命令出现在网页右键菜单里。`GM_info` 暴露处理器名（`Mix`）、处理器版本与当前脚本的 `name` / `description` / `version` / `matches` / `includes` / `excludes` / `runAt` / `noframes`。`GM_xmlhttpRequest` 走应用自己的 HTTP 客户端发起跨域请求：只发 `http` / `https`，方法限 GET / HEAD / POST / PUT / PATCH / DELETE / OPTIONS，默认 30 秒超时（脚本可用 `timeout` 指定毫秒，最长 120 秒，超时触发 `ontimeout`），响应上限 4 MiB，不自动带浏览器的登录 Cookie（需要时用 `headers` 手动传），`responseType: "json"` 会解析到 `response`；`abort()` 会通知后端真正中断请求并触发 `onabort`，失败与结束分别走 `onerror` / `onloadend`。传入 `onprogress` 会在读取响应体时按块收到进度（`loaded` / `total`，有无 `Content-Length` 由 `lengthComputable` 标出）。

## 自定义

**主题**：设置 → 外观 → 主题，改颜色、圆角、字号，可导入导出 `theme.json`。

**自定义样式**：设置 → 外观 → 编辑自定义样式，写 CSS 会应用到所有网页（新打开的页面生效，已开的标签刷新一次即可）。

```css
/* 去掉 B 站首页的推荐位 */
.bili-feed4-layout .recommended-swipe { display: none !important; }
```

**搜索引擎**：设置 → 搜索引擎，填含 `%s` 的模板即可，例如 `https://duckduckgo.com/?q=%s`。

**保存视频**：鼠标停在视频上会出现一条小工具条，最右边的 ⬇ 把视频存进下载目录。对直链 mp4 直接下载；对 bilibili 会问它自己的接口拿到当前这一 P 的地址再下载，文件带声音、出现在下载列表里、可暂停。清晰度取当前登录身份允许的最高一档——未登录通常是 720P，有会员可以更高。只能存 bilibili 的单文件版本：只提供音视频分离流的视频会明确说存不了，而不是存一个没声音的文件。

## 已知限制

- **不支持密码管理**：没有凭据库集成，也没有自动填充
- **挂起、撤销关闭、会话恢复都只记住地址**：页面会重新加载，浏览器的后退/前进历史、未提交的表单内容、已选中的上传文件都会丢。默认最多 12 个标签同时存活，超出即挂起
- **用户脚本提供 `GM_getValue` / `GM_setValue` / `GM_deleteValue` / `GM_listValues` / `GM_addStyle` / `GM_registerMenuCommand` / `GM_unregisterMenuCommand` / `GM_info` / `GM_xmlhttpRequest` / `unsafeWindow`**；同步抛出的错误会在 DevTools 控制台和 `UserData/logs/mix.log` 各留一条（`ui: userscript failed: <名字>: <错误>`）
- **翻译依赖第三方网页接口**（`cn.bing.com`；开启回退时依次用 Google 翻译与 MyMemory），接口变动或网络受限时会失败；跨域 iframe 内的文字无法翻译（同源 iframe 与开放的 Shadow DOM 可以）
- **输入法只验证到跟按键不冲突**：组合输入时不会把按键当成浏览器快捷键（实测），但候选窗跟随光标要靠真人用真输入法看
- **只能装 MV3 扩展**，且扩展的 popup 气泡打不开（WebView2 没暴露该接口），只能看扩展信息
- **Gecko 视图可以开多个标签页，标签页不是 webview**：每个 Gecko 标签在 Mix 标签栏里占一个（`w1-tab-gecko`、`w1-tab-gecko-2`…），共用一个 Firefox ESR 宿主（一个进程/窗口，宿主内每个标签一个远程 `<browser>`，只显示当前标签）；注入脚本、用户脚本、自定义样式和翻译不作用于它们；历史、缩放（含 Ctrl+滚轮）、查找、打印、静音、截图、favicon、页面标题、下载、权限提示、页面全屏以及读者绑定的快捷键已由 Gecko 宿主处理并经桥接回传；页面用 `target=_blank` 或 `window.open` 弹出的新窗口、扩展 `tabs.create` 新建的标签都在宿主里开成新的 Gecko 标签并加入 Mix 标签栏，扩展 `tabs.remove` 与 Mix 关标签互相同步（扩展关掉当前活动标签后选中哪个 Gecko 标签由 Mix 自己的关标签设置决定），扩展 `tabs.move` 与标签栏拖动标签顺序在两个方向同步；关掉一个 Gecko 标签只在宿主里关掉那一页，最后一个关掉只把运行时隐藏（随 Mix 退出才结束），重新打开视图或从关闭标签恢复时接着用同一个运行时并新开一个 Gecko 标签；多个 Gecko 标签都参与会话恢复，重启后按保存的地址重新打开；工具栏快捷键（如 Ctrl+L）只在工具条有焦点时有效
- **Gecko 视图里的下载、权限与全屏的边界**：下载进 Mix 的下载目录与下载列表——`http(s)` 由内置下载引擎下载（不带已登录的 Cookie 与来源页，暂停/取消/重试在下载列表里操作），`blob:` / `data:` 由运行时直接写入；权限提示复用 Mix 的提示层并按站点记住答案，通知与定位的拒绝/允许可用，但定位「允许」仍可能被系统权限拦下，摄像头与麦克风尚未接入提示；页面全屏时隐藏工具条，切换标签或关闭视图会退出全屏
- **Gecko 视图里的扩展没有界面**：没有工具栏按钮、弹出页、侧栏和右键菜单，`menus` / `sessions` / `search` 等 API 仍缺失，BewlyCat 的工具栏按钮和 Vimium C 的会话因此用不了；`tabs` / `windows` / `bookmarks` / `history` / `commands` / `notifications` 可用（`notifications` 由运行时的系统通知弹出，Mix 没有自己的通知界面，点击通知是否回调未验证），但书签与历史是运行时自己的库：扩展的书签不会出现在 Mix 的书签里，扩展的 `history` 只记录 Gecko 视图里的页面访问（不含其他标签页的历史，删除也只删这一份）；MV3 的后台 Service Worker 在 ESR 上会被拒绝，后台事件页可用
- **Gecko 视图只验证过脚本驱动的路径**：真实键盘鼠标输入、输入法、拖放、最小化、运行中改 DPI、宿主窗口移动都没有实测；只在官方 Firefox ESR 153.9.0 上验证过；AMO 上的真实扩展只在外壳实验里装过（SponsorBlock 0.25.3、BewlyCat 1.8.10、Vimium C 2.13.3），产品视图里只跑过自写的探针扩展
- **画布上的文字无法选中或翻译**
- **阅读模式是启发式提取**：按正文长度与链接密度打分，新闻 / 博客 / 文档站通常准确，SPA 与卡片布局的页面可能抓错区块或抓到侧栏
- **另存为只保存文档本身**：不含外链样式、脚本和图片，用浏览器打开会缺样式；跨域 iframe 与画布内容也拿不到
- **无痕标签隔离的是 cookie 与缓存**：下载的文件仍会留在磁盘上，只是不写进下载记录
- **拖出窗口的标签会新开一个进程**（与 `Ctrl+N` 同享 `UserData`，但拖出的那个关闭后不影响主窗口继续运行）
- **Linux 只做了基础适配**：`.github/workflows/linux.yml` 在 Ubuntu 22.04 上打 Debian 12 可用的 `.deb` 和 tar 包，已在 Debian 13（Trixie）虚拟机上验证启动与网页浏览；内部页按平台源（`tauri://localhost`）生成，子 webview 由 `src-tauri/src/platform/linux.rs` 移入 GTK Fixed 后绝对定位（Fixed 用不上报子尺寸的子类：widget 的 `preferred_width`/`preferred_height` 与 `preferred_width_for_height`/`preferred_height_for_width` 四个入口都返回 0,0，避免子 webview 的 size request 经 GtkBox 把窗口最小尺寸顶到当前大小、导致最大化/全屏无效或无法缩回）；浮层子 webview 在 Linux 上不透明（WebKitGTK 下透明圆角实测仍会露出白底），应用菜单只开 320 px 宽、打开子菜单期间由页面把宽度扩到 628 px 并固定右缘，关闭后缩回。WebKitGTK 未启用标准画中画 API（`requestPictureInPicture` 缺失或被拒绝），视频工具条上的画中画按钮改为把该视频固定在页面右下角的小窗播放并启用原生控件，再点一次还原布局与内联样式。启动时默认设置 `WEBKIT_DMABUF_RENDERER_FORCE_SHM=1`（环境里已有任何 WebKit 渲染变量时保留用户值）：WebKitGTK 2.44+ 默认的 DMA-BUF 帧传输在虚拟机显卡（VirtualBox VMSVGA / QEMU virtio-gpu）上画一两帧后就不再出帧，表现为滚动留白、最大化或全屏后画面仍停在旧尺寸，强制共享内存传输才能继续出帧。最大化和全屏的切换按 GDK 记录的真实窗口状态翻转，不再依赖 tao 缓存的请求值；窗口位置从 GDK 的窗口原点读写（tao 的 `outer_position` 在 Linux 上取的是阴影边距原点，恒为 0,0）。启动时若存在 `DISPLAY` 且用户未设 `GDK_BACKEND`，默认设 `GDK_BACKEND=x11,wayland`（Wayland 会话下优先经 XWayland，让居中、位置保存恢复生效；X11 打不开时回退 Wayland；没有 `DISPLAY` 时交给 GTK 自选），启动日志的 `gdk backend:` 行会写明选择（后端探测在主线程启动时缓存，命令线程不再直接调 `gdk::Display` 导致跨线程 panic）；X11 后端下若用户未设 `GDK_CORE_DEVICE_EVENTS` 则默认设为 1（GTK3 的 XI2 平滑滚动会在右键、Alt+Tab 或指针移入窗口/子控件后吞掉第一格滚轮，表现为页面滚轮时有时无；启动日志记 `gdk input:`；设 `GDK_BACKEND=wayland` 可退回原生 Wayland）。注入脚本在 WebKit 引擎上（UA 含 `AppleWebKit` 且不含 `Chrome/`，即 WebKitGTK）把根元素 `html`、`body` 的 `overscroll-behavior` 以内联 `!important` 和样式表同时改回 `auto`：WebKitGTK 2.52 及更早版本的 `EventHandler::handleWheelEventInternal` 会先按根滚动器的 `overscroll-behavior` 过滤滚动量，根元素为 `none`/`contain` 时在默认滚动前直接返回 true（WebKit bug 281300，2.54 才修），B 站首页因此整页滚轮完全无效；WebView2 行为正确，不受影响。WebKitGTK 默认开启 WebKitSettings 的 `enable-smooth-scrolling`（`ScrollAnimatorEnabled`）：滚轮事件只启动平滑滚动动画，滚动位置要等之后的渲染更新（`Document::runScrollSteps`）才变化，事件处理的下一轮任务里 `scrollY` 还是旧值；`platform/linux.rs` 创建每个子 webview 时把这个设置关掉（启动日志 `webkit input: smooth scrolling off …` 行），滚轮改走 `immediateScrollBy`，一格在事件处理内就落下。另有一个被动的捕获阶段 `wheel` 监听做兜底与诊断：下一轮任务时若所有候选滚动容器与根滚动器的位置都没变且页面没有 `preventDefault`，就由脚本按原生链规则（内层 `overscroll-behavior` 阻止传播即停）滚动指针命中的容器或根滚动器；每页第一次滚轮事件经 `ui_log` 写一行 `wheel seen …`（根/body 的 `overscroll-behavior-y`、`overflow-y`，内联样式，`y`/`now` 位置，`max`/`sh` 高度，`delta`，`pick=` 选中的容器，`moved=` 原生是否已滚动，`prevented=` 页面是否取消事件，`rescued=` 兜底是否滚动），之后第一次丢格再写一行 `wheel drop …`；原生正常滚动只留下 `wheel seen … moved=1`。启动日志的 `webview runtime:` 行记 WebView2 运行时或 WebKitGTK 版本。Ctrl/Meta+滚轮缩放的非被动 `wheel` 监听只在按住修饰键期间挂载，松开或窗口失焦即摘除，不常驻。X11 下按真实位置保存和恢复，没有可用保存位置（首次启动或旧版会话里的 0,0）时请求居主屏中央；回退到原生 Wayland 后端时不报告也不接受窗口位置，只恢复尺寸与最大化状态，启动位置由合成器决定（启动日志的 `linux display:` 行会写明当前后端）。依赖 WebView2 的能力在 Linux 上不生效或降级（扩展：WebKitGTK 没有 Chrome 扩展 API，放进 `crx/` 的 MV3 扩展仍会解包并列出，但状态标为 `unsupported`「当前内核不支持」、开关禁用，扩展页顶部有说明，扩展只在 Windows 的 WebView2 版本运行；此外还有页面截图与缩略图、挂起冻结、下载暂停 / 取消、标签内存统计、静音、外部协议交给系统程序）；macOS 未适配（`src-tauri/src/platform/` 里只有 `windows.rs` 与 `linux.rs`）
- **多显示器只做过单屏验证**：窗口位置恢复会检查是否落在某个显示器上（落空则移到主屏中央），有 7 个单测覆盖这段算术，但没有在真实的双屏 / 拔掉副屏的环境里跑过
- **混合 DPI 未测量**：代码会响应 `ScaleFactorChanged` 重排全局，但本机只有一块 96 dpi 屏幕，跨 100%/150% 显示器拖动时的对齐没有实测过。这是目前最弱的一条已知缺陷
- **上传没有接管**：下载由 `DownloadStarting` 拦截后交给内部引擎，文件选择器则完全交给 WebView2 自己的对话框，未实测
- **扩展的 DNR 规则已验证生效**：静态规则会被执行（实测 block 拒绝、allow 放行）。但还没拿真实广告拦截插件（uBlock Origin Lite）端到端跑过

## 架构依据

这一节的每一条都有实测支撑，改动前值得看一遍——它们是被验证过的约束，不是偏好。
详细的实验记录在本机的 `docs/M0-REPORT.md`（该目录不进仓库）。

**为什么用多个子 webview 而不是一个网页加 iframe**

工具栏、页面、菜单各是一个独立 webview，靠窗口坐标叠放。实测过：两个子 webview 并排时
滚动与输入互不干扰，焦点跟随点击。代价是它们**不会**跟着窗口缩放自动调整（`auto_resize`
只按比例缩放，保不住固定高度的工具条），所以 `window.rs` 在 `Resized` 和
`ScaleFactorChanged` 时重新算一遍所有边界——不要改成依赖自动缩放。

**注入脚本会进入子框架**

`initialization_script` 装在主框架，但实测标记在两层嵌套 iframe 里都存在
（`{"main":true,"frames":[{"depth":1,"keys":true},{"depth":2,"keys":true}]}`）。
所以页面内按键、手势在 iframe 里也能用。这条反直觉，改注入方式前先复测。

**菜单在页面之上是 Z 序保证的**

每个 webview 是独立 HWND，菜单的 Z 序排在页面之前，且几何上覆盖页面。它刻意排在工具条
**下方**（y 从工具条底边开始），面板挂在工具栏下面。窗口截图不能作为证据——DevTools 只能
截到一个 webview，而截桌面又依赖哪个窗口恰好在前台。

**键盘快捷键必须往前端转发**

页面内的按键工具栏收不到，只能由注入脚本通过 `shortcut` 命令转发。注入脚本不携带能重复
使用的 token（`invoke` 最终走页面的 `window.fetch`，网页包一层就读得到），每次请求带的是
一个证明 `{ doc, seq, mac }`：`mac` 用只存在于注入闭包里的密钥对「命令 + 参数 + 序号」做
HMAC-SHA256，后端重算，并按 `doc` 记下用过的序号。注入脚本只上报「用户按了哪个组合键 /
划了什么手势」，且只认 `event.isTrusted` 的真实输入；动作由后端按设置解析，网页改写页面
里的任何映射都换不来窗口动作。网页自己 `invoke("shortcut", { action })` 仍只能要白名单里
的动作，关闭窗口、最小化、F11、F12 之类会被拒绝并记一条 `refused shortcut` 日志。新增
动作时白名单、`tabs::DEFAULT_COMBOS` 与设置页的 `SHORTCUT_DEFAULTS` 要一致
（`scripts/check-shortcuts.mjs` 盯着后两者）；被拒绝的动作在那个按键上就是彻底没反应。

## 从源码构建

需要 Rust 1.90+ 和 Node 22（CI 与本地检查固定用 1.97.1）。

```powershell
# 先跑能自动化的检查：单元测试、clippy、rustfmt、内部页构建、词条、硬编码文案、命令清单一致性
powershell -File scripts\check-all.ps1

cd src-tauri
cargo build --release
powershell -File ..\scripts\build-portable.ps1
```

`check-all.ps1` 用**已安装的、磁盘上真有 `cargo-clippy` / `cargo-fmt` 的那个工具链**跑这两项检查
（`rustup component list` 可能报告组件已安装而二进制缺失，脚本按文件判断），任何一项不过就失败；
一个都没有时打印 skipped，不会静默通过。

新增 IPC 命令后必须跑一次 `node scripts/gen-commands.js`：它把 `main.rs` 里的命令清单同步到
`build.rs`（ACL 生成）和 `capabilities/default.json`（本地页面授权），三份清单不再手工维护。

产物在 `dist/Mix-<version>-release.zip`。

Linux 包由 GitHub Actions 生成：`.github/workflows/linux.yml` 在 Ubuntu 22.04 上构建，
产出 `mix_<version>_amd64.deb`（依赖 `libwebkit2gtk-4.1-0`、`libgtk-3-0` 等运行库）和
`mix-linux-x64.tar.gz`。推送后在 Actions 运行页的 Artifacts 里下载；基线选 Ubuntu 22.04
是为了让二进制在 Debian 12（glibc 2.36）上能直接运行。Linux 的内部页地址来自
`tauri://localhost`（Windows 才是 `http://tauri.localhost`），子 webview 由
`platform/linux.rs` 放入每个窗口的 GtkFixed 绝对定位，不依赖 Tauri 默认的 GtkBox 堆叠。

## 许可证

[LICENSE](LICENSE)
