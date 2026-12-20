# 从一次搜索读懂 osu!fun

[构建与测试](./development.md)　·　[项目首页](../README.md)

打开 [main.rs](../src/main.rs)，先找到 `Startup::load`。后台任务读取配置、检查下载历史并初始化网络客户端，再把准备好的数据交给 UI 线程。接着找到 `cx.new`，GPUI Kit 会把它返回的 `Entity<Studio>` 放进窗口的根视图。

用户滚动、切换页面、修改筛选时，GPUI 会多次调用 [Studio::render](../src/ui/mod.rs)。元素树会重建，选中的谱面、搜索框和下载队列则保留在 [Studio](../src/studio.rs) 及其子实体中。

## 先跟一遍搜索

假设你输入了 `quaver`，按回车，然后在结果回来前又清空了搜索框。第一条请求可能最后才返回。界面凭什么知道该显示哪一批结果？

```mermaid
sequenceDiagram
    participant UI as 搜索框
    participant S as Studio（UI 线程）
    participant D as Discovery
    participant W as Latest 工作线程
    UI->>S: 提交 quaver
    S->>D: reset 后调用 begin
    D-->>S: 请求序号 1
    S->>W: 提交查询快照 1
    UI->>S: 清空搜索框
    S->>D: reset 后调用 begin
    D-->>S: 请求序号 2
    S->>W: 提交查询快照 2
    W-->>S: Event::List(2, 新结果)
    S->>D: complete 接受序号 2
    S->>S: cx.notify() 通知界面更新
    W-->>S: Event::List(1, 旧结果)
    S->>D: complete 忽略序号 1
```

从以下五个位置依次读下去。图中的序号从 1 开始，实际程序会沿用窗口内上一次的序号。

1. 在 [Studio::new](../src/studio.rs) 搜索 `InputEvent::PressEnter`。输入框由独立的 `Entity<InputState>` 保存，已经提交的关键词保存在 `query.text`。清除按钮需要同时处理这两份状态。
2. 在 [discovery.rs](../src/studio/discovery.rs) 看 `clear_search`、`refresh` 和 `Discovery::begin`。重置列表时保留 `serial`，发请求时把新序号写入 `pending`。试着推演一下，如果每次重置都从 0 开始，两个请求就会共用序号 1。
3. 在 [Latest::submit](../src/studio/work.rs) 看 `bounded(1)` 和 `force_send`。默认两个线程可以同时查询，队列只为还没开始的请求保留一个位置。替换队列中的任务无法撤回已在执行的请求。
4. 在 [Api::list](../src/api.rs) 看不同数据源怎样返回统一的 `Page`。随后回到 [Studio::receive](../src/studio.rs) 的 `Event::List` 分支，跟进 `receive_list` 和 `Discovery::complete`。只有序号匹配才会更新游标和卡片。
5. 在 [Studio::grid](../src/ui/library.rs) 找到 `uniform_list`。GPUI 按行请求元素，一行里才有多张谱面卡片。接近底部时，`prefetch` 用 `on_next_frame` 推迟续查，避免在本次布局途中改动行数。

## 再分清三个动作

| 想做的事 | 项目里的写法 | 可以对照的代码 |
| --- | --- | --- |
| 等待消息，期间允许界面响应 | `cx.spawn` 配合 `recv().await`，在 `view.update` 里短暂取得状态的可变访问权 | [Studio::new](../src/studio.rs) |
| 执行阻塞请求或耗时计算 | 用工作线程执行查询，或用 `cx.background_executor().spawn` 计算星级 | [Latest](../src/studio/work.rs)、[Studio::refresh_ratings](../src/studio/viewer.rs) |
| 告知界面状态变化 | 数据到达后调用 `cx.notify()`。预览播放时还需要 `window.request_animation_frame()`，因为物件即使没有新消息也会移动 | [Playback::render](../src/ui/viewer.rs) |

容易混淆的是 `async` 和后台线程。GPUI 的 [Context::spawn](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app/context.rs#L215-L234) 把弱句柄交给任务，实际调用的 [App::spawn](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L2708-L2722) 在主线程运行。直接在里面执行阻塞式 HTTP 请求，仍然会卡住窗口。

## 跟着一次拖动读预览播放器

在 [预览会话](../src/studio/viewer.rs) 中，`PreviewState` 的四个分支分别表示关闭、加载、就绪和失败。只有就绪时能取得 `Entity<Playback>`。退出预览会释放这份句柄。子实体通过 `WeakEntity<Studio>` 访问共享图片，避免父子相互持有强引用。

1. 点击 [时间轴](../src/ui/viewer.rs) 后，回调在播放实体上调用 [Player::seek](../src/preview.rs)，立即更新画面的目标时间。
2. [音频线程](../src/preview/audio.rs) 收到完整的目标状态，包含跳转位置、播放状态、静音和倍率。连续操作时可以合并等待中的命令。即使跳转后立刻暂停，最后一条命令仍带着跳转目标。
3. 每次跳转都分配独立的 `Arc<Seek>`。旧解码器只能修改自己的位置，无法把新时间轴拉回去。正常播放时，画面用实际时间差推进，再用音轨校正偏差。
4. 窗口失焦时预览仍可见。暂停或隐藏后，`Playback::render` 停止请求下一帧。按键由 [窗口快捷键](../src/studio/shortcuts.rs) 转发给同一个播放实体。

## 从感兴趣的功能继续读

| 问题 | 入口 | 重点 |
| --- | --- | --- |
| 为什么清理下载记录后进度不会串到另一张图？ | [Library::transfer_job_mut](../src/download.rs) | 谱面集 ID 缩小范围，`Arc::ptr_eq` 确认是哪一次下载 |
| 中断补图后，为什么不会跳过一页？ | [扫描循环](../src/batch.rs) 和 [SQLite 提交](../src/batch/index.rs) | 一页数据和下一页游标在同一事务内提交。重启后还要重新核对本机曲库和队列 |
| 快速切页后旧封面为什么不会重新占满缓存？ | [Images::accept 和 evict](../src/studio/images.rs) | 批次编号拒绝旧结果，淘汰顺序同时考虑本帧是否可见和上次使用时间 |
| 音频每 40 毫秒上报一次，唱片怎么还能平滑转动？ | [VisualClock](../src/studio/music.rs) 和 [rotating_layer](../src/ui/music/stage.rs) | 音频提供时间基准，GPUI 在已有场景上推进旋转。暂停时固定角度 |
| 读取成绩和清理曲库有什么区别？ | [成绩读取](../src/lazer/scores.rs)、[清理计划](../src/lazer/cleanup.rs) 和 [提交与撤销](../src/lazer/cleanup/storage.rs) | 查询只读，清理先验证选择，再操作工作副本，提交前重新核对原库 |

## 哪些设计值得沿用

**把规则放在可以独立测试的类型里。** 比如 `Discovery::complete` 只接收序号和结果，返回新增范围。它不需要窗口、网络连接或 GPUI 上下文。是否选中第一张卡片、是否继续加载由 `Studio::receive_list` 决定。

**让所有入口复用同一套操作。** [下载页的重试按钮](../src/ui/queue.rs) 只发送 `QueueAction::Retry`。[下载调度](../src/studio/downloads.rs) 检查任务是否允许重试、重置取消标记、安排保存并填补空余下载槽位。可以对照私有字段 `paused` 和公开的只读方法 `paused()`，再读 Rust 的 [模块可见性](https://doc.rust-lang.org/reference/visibility-and-privacy.html)。

**区分可以覆盖的数据和必须交付的消息。** [Progress](../src/studio/work.rs) 让同一任务的等待进度只占一个位置。界面取走进度后，下一次更新才会再次通知。完成、失败和导入结果单独投递，避免刷新进度时丢失任务的最终状态。

**追踪耗时操作在哪个线程完成。** [Studio::save](../src/studio/persistence.rs) 短暂合并请求，再在 UI 线程复制配置快照。单个写入线程执行 [Library::save_to](../src/download.rs)，用临时文件替换旧配置。写入期间最多保留一个等待快照。退出时主动提交尚未处理的修改，关闭通道并等待最后一次写入结束。

## 用测试验证自己的理解

从仓库根目录运行下面的命令。第一个测试直接给状态机喂入乱序结果，第二个在内存窗口里点击清除按钮，第三个检查隐藏和恢复时的下一帧请求。它们不需要登录或修改游戏曲库。

```shell
cargo test --locked stale_response_and_retry_do_not_clear_loaded_results
cargo test --locked --features ui-tests both_search_clear_buttons_immediately_restore_the_selected_feed
cargo test --locked --features ui-tests preview_requests_frames_only_while_playing_and_visible
```

再读一遍第一个测试。旧响应到达后，除了列表内容没有变化，`assert!(f.loading())` 还保证了新请求仍在等待中。如果先清除 `pending` 再检查序号，真正的新结果也会被丢弃。

想看并发代码怎样验证，可以读 [慢磁盘模拟测试](../src/studio/persistence.rs) 中的 `slow_writer_keeps_only_the_latest_waiting_snapshot`。测试让第一份快照停在写入途中，然后连续提交四份新快照。解除等待后，写入线程应该只写入第一份和第五份。这里用通道控制时序，避免依赖机器速度猜测线程进度。

想按类型浏览源码，可以运行 `cargo doc --locked --no-deps --document-private-items`，然后打开 `target/doc/osufun/index.html`。源码中的 `//!` 介绍模块，`///` 说明类型或函数，`//` 记录局部实现的理由。详见 [Rustdoc 编写指南](https://doc.rust-lang.org/rustdoc/how-to-write-documentation.html)。
