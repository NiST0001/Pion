# Retained rail 审查与暂停接续修复

## 范围与证据

审查当前工作树相对 HEAD 的三份 diff：

- `native/gpui/src/backend_workspace/history.rs`
- `native/gpui/src/history_browser.rs`（实际路径位于 src 根）
- `native/gpui/src/backend_workspace/history_tests.rs`

为核实调用关系，另读 Root 输入准入、owner pump、chat projection 和 complete browser 实现；实现与测试均未修改。仅执行三文件 `git diff --check`，通过；未运行回归、构建或 GUI，未读取用户资料。

真实旧窗口已有“加载完成后正文上滚、第 645/663 项跳转成功”的收据。现场 `SourcePending` 尚未复现。本轮纯数据修复覆盖一种源码状态，现场根因继续待对应状态证据。

## 确切问题：短暂输入暂停丢失已确认 deferred 意图

位置：`backend_workspace/history.rs:77–88,273–292`；准入来源见 `glass_window.rs:766–777,1814–1815`。

可达链：

1. Context 的完整用户索引已接入，用户明确点击预览以外的真实 SDK 用户；`jump_from_rail` 将它保存到 `deferred_jump`，等待 Full。
2. 用户仅切离窗口。Root 的 `backend_input_allowed` 因 `window.is_window_active()` 返回 false，进而 `history_input_allowed=false`。
3. 下一次 pump 调用 `synchronize(selection, self.active && allowed)`；选择和阅读手势均未变，仍执行 `deferred_jump.take()`。
4. Full 随后真正采用；用户回焦时已无最后明确目标可接续。临时 picker、焦点陷阱或模态同样可走 allowed=false。

这属于新增 deferred 状态的确切生命周期缺口。现有测试只直接调用 `resume_deferred_jump` 验证失败／新 Full／手势替换，绕过生产路径的 synchronize，故未覆盖。

还有相邻的消费顺序问题：`resume_deferred_jump` 先 take 并返回已就绪目标，随后才判断 `deliverable`。即便只移除 synchronize 中的清理，若目标恰在暂停时就绪，仍会被消费后丢弃。已建立的 `CompleteJump` placement 也在 `!deliverable` 时直接清除；仅修 deferred 清理仍会留下这个暂停窗口。

### 最小修法建议（由父任务整合）

- 将选择／真实所属退休与短暂输入暂停分开；同 selection 的 allowed=false 暂停投递，保留已验证 deferred 意图。
- 仅在 deliverable 时取用 deferred；选择、真实阅读 scope／gesture 变化继续退休，用户新点击继续覆盖最后目标。
- 若已转成 CompleteJump placement 后遇到单纯输入暂停，沿原票据、SDK ID 和手势存回待投递状态，或保留 placement 到可投递时复核。真实隐藏／路由更换仍按所属规则退休。
- 保持零额外 History RPC，沿现有 pump 恢复即可。

建议失败用例：沿 `early → deferred FIRST → synchronize(SELECTION,false) → Full adopted → synchronize(SELECTION,true)`，断言原目标和手势接续到新 Full 的真实 root。再覆盖“暂停期间 Full 就绪”和“placement 已建立后失焦”；真实手势改变／换选择应退休，且 pending／transport ticket 无变化。

## 本轮最小修复与定向验证

本节接续上述只读审查；改动限 `backend_workspace/history.rs`、`history_tests.rs` 与本记录。

- 同 selection 的 inactive／allowed=false 仍退休原采样 active／普通 queued click，保留已经确认的 `deferred_jump`。
- pump 的 `take_rail_jump` 在 deliverable 前只做原 selection／真实 gesture／scope 退休及暂停接管，暂停时保持明确 SDK 意图；隐藏造成的 gesture 缺样只等待，返回有效样本后再核。
- 已建立的 `CompleteJump` 遇暂停时转回原 selection／ticket／SDK ID／gesture 的 deferred 槽，避免后续投影消费。返回后沿实际采用的 navigation root 与真实用户 landmark 接续，最终 `complete_jump_current` 仍核实际 physical position。
- 新 direct click 优先于旧 deferred；生产 `jump_from_rail` 通过原索引、用户与手势核验后清旧 deferred，随后按新目标建立 placement 或替换等待目标。该替换代码保持原样；普通 Jump／movement 准入规则保持。
- 无新 counter、timer、RPC 或 root 证明；实际源请求与 transport 票据继续归原 owner。

验证顺序：先仅加 `deferred_sdk_intent_survives_same_selection_input_pause_until_full_is_deliverable`，以旧实现运行，实际 1 个用例失败，断言为 `temporary inactive/allowed=false keeps the explicit SDK target`；随后修改实现并补暂停中 Full 就绪／隐藏缺样、已有 placement 暂停后新 root 接续、真实 gesture／scope／selection 退休和 direct click 优先用例。

最终命令（复用现有离线缓存）：

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target \
cargo test --offline --manifest-path native/gpui/Cargo.toml \
  --bin pion-native-dev backend_workspace::history::history_tests -- --nocapture
```

结果：13 个定向用例通过；三个文件 `git diff --check` 通过。首次探测使用错误的 exact 模块路径而筛到 0 个，已改为上述实际模块路径执行；中间测试夹具编译／数据修正后重跑，最终结果如上。新 direct click 的生产槽替换顺序另经静态核对，测试覆盖入口选取优先级。完整 headless 由父任务统一执行；本轮未运行 GUI、Node、认证、网络、安装或读取用户资料，真实窗口暂停／恢复与 IME 仍待父任务验收。

## 其余重点结论

### navigation ticket 与 index 配对

未找到当前可达状态中两者选到不同 root/index 的路径。虽然两个 getter 独立 fallback，当前赋值约束保持一致：

- 完整提交同时安装 index、index_ticket、complete_index_ticket，并清 Context／early index。
- 早期索引的 root 与 index 来自同一个 `EarlyHistoryIndex`，同时受 `owns_context_index` 检查。
- complete 来源失效保 index，清 index_ticket；两 getter 同时落到 retained 完整缓存或 retained Context。
- legacy 来源变更同时清 index 与 index_ticket，且 legacy 无 retained complete 分支。

故当前 diff 无需因这组 getter 新加阻断。后续若更改安装顺序，可优先提供返回 `(ticket,index)` 的共享访问口表达同一选择，沿现有状态即可。

### deferred 到新 root、SDK 用户与 gesture

除上述暂停丢失外，当前接续正确核 selection、gesture 的 scope／generation，并要求目标在实际采用的 navigation index 中仍是用户 landmark；Full 后 placement 再核真实 physical position。assistant／已移除用户会退休。

`resume_deferred_jump` 语法上允许 Context 中已显示的用户直接投递；本轮 deferred 的来源是当前 Context 中缺失的用户，同 scope 下 `wants_context_preview` 阻止用另一 Context 替换旧预览，因此该目标获新 root 的可达接续来自真正 Full 提交。未发现从尚未采用的 worker／wire ticket 提前改写 root 的路径。

### placement 与临时禁读

`jump_from_rail` 对现存非 CompleteJump placement 的拒绝、`prefetch_history_index` 对 placement 的等待均为 HEAD 已有门，本轮未增加。CompleteJump 允许后续 complete jump 覆盖。新增影响是 deferred 在临时 allowed=false 时直接丢失，以及既有 CompleteJump 清理继续覆盖新的接续路径，见上方问题；当前纯用例尚未证明完整 pump 的暂停／恢复行为。

### RPC、source 与票据

complete 路径的新 rail、resume 和 CompleteJump 仅查询已接受显示与本地 SDK 身份，未增加 History RPC。legacy Jump 原 RPC 路径保持。retained 使用原已接受 root；新 Full 接续取真正已采用 root，未制造 ticket 或补造 source。原 read/save 仍使用 `index_ticket/index`，source refresh、真实 pending 和普通失败归原 owner。

公共功能约束中“源失效仅保只读外观”的描述仍与本轮本地导航行为有差异，建议父任务统一同步，并将上述暂停修复后的实际边界写明。
