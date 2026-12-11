# 只读审计记录格式

这是源代码静态审计。全部生产文件只读，仅允许写自己所属的 `Sxx-review.json`、`Sxx-review.md`。输入 `Sxx-input.json` 含所有分配文件、行范围、hash和词法候选。候选仅作定位；检查完整文件的生产段，补充未匹配的准入/失败升级/配额/隐式过滤。Bridge只核分配范围，分支起始行决定归属。

JSON顶层：`scopeId`, `coverage`, `mechanisms`, `unresolved`, `summary`。

`coverage` 每个输入文件/segment一条：`file`,`start`,`end`,`status`（`reviewed`/`partial`/`upstream-excluded`）, `candidateDisposition`（对象，键为候选行号；值为机制ID、`ordinary`、`test`、`upstream`或`unresolved`）, `unreviewedRanges`, `notes`。所有输入候选都要归类；纯显示/取值/数学控制流标ordinary。上游来源可证明的原始文件标upstream-excluded并给来源证据，Pion补丁另立机制。实际未查完须partial并列行范围。

`mechanisms` 每条：`id`（Sxx-001递增）、`title`,`file`,`line`,`endLine`,`symbol`,`trigger`,`action`,`blastRadius`,`release`,`classification`（`extra-policy`/`repeated-admission`/`product-rule`/`protocol`/`identity`/`resource`/`format`/`upstream`/`uncertain`）、`activity`（`normal`/`explicit-tool`/`experimental`/`dormant`/`unknown`）、`origin`（`sdk`/`pion-main`/`native-added`/`working-tree`/`mixed`/`unresolved`）、`originEvidence`,`sdkEvidence`,`family`,`notes`。

一个机制可覆盖多处同义分支，源码额外位置放notes；正常业务也应分类，勿全部叫多余防御。原请求真实pending与已结束失败后人为锁存分开；policy/group和实现位置两套量都保留。SDK或Git来源只有读到证据才写，未知就unresolved，当前main缺文件仅说明路径，不自动证明政策为迁移新创。Git作者不证明具体LLM作者。用短中文写说明，代码引用精确file:line。

若SDK对照所需，可只读安装SDK1.4.0的对应public entry；禁止执行SDK/认证/网络/GUI/安装/测试/构建/真实资料；可执行自己写的静态分析脚本、git读取和文档JSON校验。避免读完整用户session/profile。不调用任务工具，不再委派。

MD简短总结覆盖/最严重扩大/新增来源/未核问题；返回父级仅报告输出路径、覆盖文件和候选数、机制数、未核数，避免将大表重复回传。
