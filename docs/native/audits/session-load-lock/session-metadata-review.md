# Node 列表源最终只读评审

原评审范围：`session-metadata-projection.ts`、`session-discovery.ts`、`session-token-total.ts`、两个 cache，以及 Bridge → AgentService → project-catalog 的生产调用与收尾链。原评审仅写报告；本轮修复限 projection、discovery 的 preview 消费、直接回归及本报告。其他 source 保持冻结。

## 确认缺陷

### P2：首条用户预览仍完整解码巨型 text，已够预览和隐藏块同样解码

位置：`src/main/agent/session-metadata-projection.ts:41–45,66–79,111–115`；`session-discovery.ts` 的 `readMetadata` 在投影完成后才截取 120 个 Unicode 标量。

`content()` 对字符串调用 `value()`，对数组中每块的 `text` 也无条件调用 `value()`；后者完整 `toString('utf8')` 和 `JSON.parse`。因此：

- 首条用户正文为巨型字符串时，列表仅用前 120 个标量，仍同步解码整段正文。
- 已有足够预览文字时，后续 text 块仍完整解码。
- `redacted:true`、块级 widget，以及非 text 块的同名 text 字段，均在后续筛选前完整解码。

这条链真实连接原生 `streamSidebarMetadata`；单个文件完成前尚无该会话行，巨型用户文字仍增加首行等待、分配与事件循环占用。现有 244 MiB 用例覆盖巨型工具 text 和用户 image.data，绕过了上述用户 text 分支。

最小复现建议：直接构造 `MetadataLine(Buffer.from(JSON.stringify(entry))).project(true)`，临时记录传给 `JSON.parse` 的最大字符串长度，分别使用以下三项，每处 `large` 为 2 MiB 的 `x`：

1. `message:{role:'user',content:large}`。
2. `message:{role:'user',content:[{type:'text',text:'visible'},{type:'text',text:large,redacted:true}]}`。
3. `message:{role:'user',content:[{type:'image',text:large,data:'ignored'}]}`。

本轮纯内存复现三项均得到 `maxParsedChars:2097154`。最小修复方向是复用现有字节 skip，先按最终块 type/redacted/widget 资格选中，再仅解码预览所需前缀；保字符串转义、UTF-8 码点及重复键的最终值语义，无新增大小拒绝门。

## 本轮修复接续

- `MetadataLine` 保留原 `stringEnd`／`skip` 字节扫描；正文仅取原剩余 120-scalar 预算对应的编码前缀。JSON 单标量最长为两个六字节 surrogate escapes，因此 UTF-8 解码输入至多 `12 × remaining` 字节；系统 `StringDecoder` 留住切片末尾的半个 UTF-8 字符，末尾半个 JSON escape 先剔除，再交现成 `JSON.parse`，最终按 Unicode scalar 截取和替换孤立 surrogate。
- 每块先完成字段扫描，取最终 type、redacted、widget 资格及最后 text 范围，再解码所需前缀。数组只累计最终预览字符串和当前块描述；复用首轮 skip 已采集的完整 content／当前 text 终点，省去巨 text 的重复 stringEnd 扫描。够 120 后直接采用首轮已扫描的 content 终点，后续块无二次扫描、text 解码／parse／数组 retain。空 text 块仍参与原 separator，字段顺序和重复键沿最后值语义。
- discovery 直接消费已截好的字符串，移除原全 content 数组的第二轮截取。完整物理行、所有文件后续行、EOF 与真实 close 继续读取；五类 Token 标量采集保持独立，末尾 name、messageCount 和 activity time 继续采用。
- 新增超大 first-user multi-text 内存 fixture：隐藏 redacted／widget、image 同名 text、可见巨 text 及其后八块巨 text。记录实际 Buffer/StringDecoder 解码输入和 JSON.parse 入参：各自上界为 1440 字节与 1442 字符，projection 只保最终 120-scalar 字符串。另覆盖 literal／escaped emoji、孤立 surrogate、UTF-8／escape 切片、空块 separator、顺序及重复键。
- 文件 fixture 在巨型 first-user 两块正文后追加全部五类 Token、最终名称和最新活动时间，核最终 preview、totalTokens=15、count/time/name 和实际 close。

### 本轮实际验证

- Red：新增 preview 回归在旧实现下两项失败，确认仍返回全正文／全块数组；未修改其他 source。
- Green：`vitest run tests/unit/sessions/session-metadata-preview.test.ts tests/unit/sessions/session-discovery.test.ts`：17 通过、1 个既有跳过。
- `tsc --noEmit --pretty false -p tsconfig.node.json` 通过。test types 最后仅报冻结文件 `tests/unit/host/native/native-history-transfer.test.ts:115,153,157` 的 AgentMessage/content 与 SessionEntry 字面类型错误；本轮两个回归文件已无类型报错。首次尝试 `--incremental false` 被 composite 配置拒绝，随后沿现有配置检查。
- 静态复核 AGENTS 的显示与 owner 规则；既有 120-scalar 预览和完整读取契约保持。未做真资料、SDK Agent、GUI、Auth、network、install 或提交。

## 其余重点核对

- 引号反斜杠奇偶处理、普通 JSON 转义、中文／emoji、content 在 role 前，以及重复 role 的最后值，本轮纯内存样例结果正确。content 范围保存到消息对象结束后再投影，顺序保持；重复 content 也更新最后范围。
- messageCount 按物理 message 条目累加；活动时钟仅取带 content 的 user/assistant，取最大有效时钟；预览排除消息／块 widget 与 redacted；session_info 的空白名称和缺 name 会清除旧名。未见这些正常生产形态的额外源码缺陷。
- 五类 Token 来源为 assistant、独立 usage、toolResult、compaction、branch_summary；entry ID、provider/api/responseId、toolCallId 按当前标量语义去重。cost 未知跳过 cost，无连带 metadata 失败。本轮纯内存五类合计 15，重复 response 仅记一次，cost:null 保持结果。
- 默认 FS 的 warm 路径在 `readSessionTokenSnapshot` 前固定为同一 `localTokenFilesystem`，随后比对一次 stamp；本轮既有定向回归通过。Ledger 继续独立完整解析、原始文件 receipt 哈希和完整 entry/message 哈希，未借用 sidebar 弱标量回执。
- stream 退休仅结束消费者；真实 scan/result 留在 Discovery bucket.pending，readFile 的 finally 持有并等待实际 close。pending bucket 保留至扫描收口，Discovery.drain 捕获实际 result；Bridge.shutdownServices 的三个 drain 与 AgentService.projectCatalog.drain 已接入。评审所见原生退休顺序先 retire catalog，guard 阻止后继源准入，既有 next/return 和 scan 分别沿原 owner 收口。
- project-catalog 的普通 iterator.next 失败经 `read()` 转为该 cwd 的 unavailable；catch 中 guard 仍有效时正常返回。外层 merge 因 guard 失效退出归当前 catalog 退休，未见普通源错误污染其他 projects 的路径。iterator.return 的普通拒绝也在分支 catch 局部处理。此前 3000 行／3002 页问题已由当前 merge 改动及现有 2 页回归覆盖，本报告未列为缺陷。

## 实际验证

- 静态阅读上述生产链及现有相关回归；修改前检查 git 状态，保留所有既有改动。
- 纯内存转译执行 MetadataLine／MetadataTokens：复现巨型用户 text 解码，核对转义／顺序／重复 role 和五类用量。首选 Node `--experimental-transform-types` 启动被当前 Node 拒绝，随后使用现有 TypeScript 的内存 transpileModule 执行成功，无文件产物。
- 已执行一条既有测试：`vitest run tests/unit/sessions/session-token-total.test.ts -t 'default filesystem warm cache avoids reopening while ledger and explicit total reads stay independent'`，通过，其他 42 项跳过。
- 未执行整套测试、构建、GUI、真实 profile、SDK Agent、认证、联网、安装或提交；无 source/tests 修改。真实性能窗口与实际关闭交互留待所属验收。
