# S06 Bridge 分段6只读审计

- 覆盖：`src/main/agent/agent-bridge.ts:7001-8400`，1 文件/1 段，1400 行已实读；分配范围未读 0。文件其余范围归其他审计段。
- 候选：163；151 归机制、12 为类型声明/原样错误传播/跨段已有调用。词法候选与机制数分别统计。
- 机制：53，策略族 43；逐项分类、触发、影响和释放见 JSON。无命中的空表降级、全池重启、隐式receipt过滤、诊断遮蔽、2秒回落等已补录。

## 影响扩大较明显

1. `:7166-7176`：任一后台非空闲、未发队列、交互或能力隔离阻断全局提供商配置/认证；`:7180` 成功后停止全部保留后端。
2. `:7629`：私有导出未知锁存，后续全Bridge导出要求重启；与`:7651`真实pending槽分别记录。普通会话继续。
3. `:7632-7649`：导出要求清空排队，叠加运行、checkpoint、权限/提问等长条件链。
4. `:8042-8052`：统一backend可用性将providerReload、新建/revert、能力apply/quarantine和路径隔离传播到状态、诊断与Pending导航。
5. `:8257-8275`：普通live消息身份依赖能力与STATE缓存双回执；有真实事件且缓存未暖时仍会省略scope。

## 来源和界限

- 已对比指定HEAD/main/mergebase；main已有的全池门、导出锁、名称上限等仍记Pion策略，未归Pi原有。
- 当前工作树新增四个会话偏好setter的captured guard；原生Auth/Send/Resume/诊断适配有HEAD分支接线证据，首次引入提交及作者未推断。
- SDK 1.4.0 public RPC入口已读：模型按ID查目录、thinking setter只await send、改名trim/非空、compact/export直接交session；SDK内部策略对照保留未核。
- `7003/7007`是7001前起始lease的续调用；不在S06重复计数。`8400`cwd比较起始属本段，后续catch和refresh末段归下段。

## 未核与验证

未核问题 5 项，详JSON `unresolved`：段外通用guard、SDK内部同义策略、导出unknown触发、首次来源、跨段model lease。分配段已实读与依赖实现未核分开记账。

仅静态读取、git对照与JSON/候选/ID/SHA校验。生产SHA保持 `b69d13558cfbb27c3e087f8966871ebcb518acb3836b5058ca705755e0059285`；未执行测试、构建、SDK、认证、网络、GUI、安装或真实用户资料读取。
