# GPUI P0：候选依赖许可证声明清单

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](../history/gpui-p0-decision-record.md)。

日期：2026-11-02。依据 [隔离探针证据](../history/gpui-p0-probe-evidence.md) 的 `tests/fixtures/gpui-p0-probe/Cargo.lock` 和固定依赖，逐目标记录 Cargo **normal + build 边**涉及的包版本及 manifest 许可证声明。这是探针的候选图，发行物、完整 Pion 依赖和法律审查仍待确认。

## 结果与范围

| 图 | 第三方包版本数 | 含本地 probe | 不同声明原文 | license 缺失 | `license_file` 元数据非空 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Linux `x86_64-unknown-linux-gnu` | 504 | 505 | 28 | 0 | 0 |
| Windows `x86_64-pc-windows-msvc` | 396 | 397 | 27 | 0 | 0 |

本地 probe 自身 `pion-gpui-p0-probe 0.1.0` 没有 `license` 声明；上表第三方统计排除它。每个不同名称、版本计一项，同包多个版本分开；构建宏、build 脚本及其 Cargo 图中的依赖也计入，重复树节点只计一次。`license_file` 为空表示 manifest 未指定该字段，实际包内仍可能有 LICENSE、NOTICE 或其他独立资源条款。清单未逐个审阅这些文件。

完整版本、原文声明、registry 来源和锁定 checksum：

- [Linux 清单](../../../tests/fixtures/gpui-p0-probe/licenses-linux.json)，SHA-256 `f9fdb75c72a713356c2de067852a155eb43cabe3b13cfdcc5d18f2c2d027eb2b`。
- [Windows 清单](../../../tests/fixtures/gpui-p0-probe/licenses-windows.json)，SHA-256 `cba66ded7cfaaf5a242eba47df944aee2a29590785fce5c315964aef3b6855bd`。

清单仅投影 Cargo 输出的目标过滤树；metadata 中有额外解析包时，以该树筛选。树是 Cargo 依赖解析视图，包的不同 feature、host/build 与 target 编译单元可能合并；清单本身未证明某文件实际链接或发行。Windows 在 Linux host 上解析，Windows 编译、跨编译 host 单元的最终集合与发行产物仍待各平台构建后复核。探针无根 dev-dependencies，本次也未把 dev 边纳入。其他 feature、目标、release 配置、构建工具和后续产品依赖需要重新生成。

## 声明原文统计

按 Cargo metadata 的 `license` 字符串原样分组，保留顺序、括号和旧式斜线；同义形式未合并。每格是不同第三方包版本数，两个目标间有交集，勿相加视为联合去重数。

| 声明原文 | Linux | Windows |
| --- | ---: | ---: |
| `(Apache-2.0 OR MIT) AND BSD-3-Clause` | 1 | 1 |
| `(MIT OR Apache-2.0) AND Unicode-3.0` | 2 | 2 |
| `0BSD` | 2 | 2 |
| `0BSD OR MIT OR Apache-2.0` | 1 | 1 |
| `Apache-2.0` | 23 | 20 |
| `Apache-2.0 OR BSL-1.0` | 1 | 1 |
| `Apache-2.0 OR GPL-2.0-only` | 1 | 0 |
| `Apache-2.0 OR MIT` | 55 | 45 |
| `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | 2 | 1 |
| `Apache-2.0/MIT` | 4 | 3 |
| `BSD-2-Clause` | 1 | 1 |
| `BSD-2-Clause OR Apache-2.0 OR MIT` | 2 | 2 |
| `BSD-3-Clause` | 7 | 6 |
| `BSD-3-Clause OR Apache-2.0` | 2 | 2 |
| `CC0-1.0` | 1 | 1 |
| `CC0-1.0 OR MIT-0 OR Apache-2.0` | 0 | 1 |
| `ISC` | 3 | 0 |
| `MIT` | 102 | 61 |
| `MIT / Apache-2.0` | 2 | 1 |
| `MIT OR Apache-2.0` | 230 | 189 |
| `MIT OR Apache-2.0 OR Zlib` | 6 | 6 |
| `MIT OR Zlib OR Apache-2.0` | 2 | 2 |
| `MIT/Apache-2.0` | 22 | 16 |
| `MPL-2.0` | 1 | 1 |
| `Unicode-3.0` | 18 | 18 |
| `Unlicense OR MIT` | 6 | 7 |
| `Unlicense/MIT` | 2 | 2 |
| `Zlib` | 2 | 2 |
| `Zlib OR Apache-2.0 OR MIT` | 3 | 2 |

表格是 SPDX 风格声明统计；旧式斜线表达式需要人工处理，未在此替换为 `OR` 或推断许可选择。准确性取决于包作者的元数据，尚未校验所有 SPDX 标识版本及例外、包内容或发布人的权利。

## 待人工审查

- 两个目标均有 `option-ext 0.2.0` 的 `MPL-2.0`；Linux 有 `self_cell 1.3.0` 的 `Apache-2.0 OR GPL-2.0-only`。核原包条款、选择及实际分发边界，保留必要的源码及声明判断；当前没有作出许可选择或兼容性结论。
- 两目标都有 `encoding_rs 0.8.44` 的 `(Apache-2.0 OR MIT) AND BSD-3-Clause`，`unicode-ident 1.0.27`、`unicode-properties 0.1.5` 的 `(MIT OR Apache-2.0) AND Unicode-3.0`；`rustix 1.1.6`（两目标）和 `linux-raw-sys 0.12.1`（Linux）含 `WITH LLVM-exception`。审查组合条款、例外及相关文件。各目标 18 项 `Unicode-3.0` 原文和其他 Unicode 数据也需核各自内容。
- 含 `/` 的旧式声明 Linux 30 个、Windows 22 个；版本和原文逐项保存在 JSON 中，可用下方 Python 查询。另检查所有组合表达式的原版 LICENSE/NOTICE、版权人及嵌入代码；自动统计无 license 缺失只覆盖 manifest 字段。
- `gpui-kit-assets 0.8.1` 的包声明为 `Apache-2.0`，但其包内 `LICENSE-LUCIDE` 明列 Lucide ISC 与所列 Feather 派生图标 MIT 文本。已读取该文件及 `build.rs`：脚本读取 `assets/icons`，生成带 `include_bytes!` 的条目，并从 `default-icons.txt` 生成默认嵌入资产；实际产物包含哪些图标仍需核对。应核每项资源来源、对应通知与版权，按实际分发方案评估保留方式。
- 全图其他 crate 的附带源码、字体、图标、图像、Unicode 数据、shader、测试/构建生成资源和嵌入/下载资产尚未逐项审核；尤其核实际字体文件及系统字体的来源、许可证、再分发与子集化条件。包级 `license` 无法替代资产级清单。
- 系统动态库、Windows SDK/运行库、C/C++ 工具链及被 vendored 或动态加载的原生库不由该 Cargo 表完整覆盖；核各平台真实产物、动态依赖、构建日志和运行路径。先前 Linux 测试 ELF 的 `readelf` 仅反映无 GUI 测试构件的裁剪结果。
- Node 运行时、pi SDK、npm 生产依赖、`node-pty` 和其平台二进制、插件与 sidecar 均在本 Cargo fixture 之外；实际 Node 分发策略及 ABI 未定，须单独列清单和审查。系统浏览器等独立程序及其依赖也需按实际产品边界分析。

本记录区分上游**声明**、已读取的个别 LICENSE 文本和未来**发行法律结论**；未完成所有原文与来源核验，未评估整体兼容性、合规义务或给出法律意见。G0 的许可审查仍有待完成。

## 实际命令及可复核方法

沿用 `/tmp/pion-gpui-p0.c2w4nWKX`、其独立 Cargo/rustup 与工作副本；完整版本、安装来源、隔离环境和既往检查见[探针证据](../history/gpui-p0-probe-evidence.md)。这次仓库和临时副本锁 SHA-256 均为 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`，目录未配置额外 Cargo config。以下命令退出值均为 0，stderr 空；两目标均离线命中已有缓存，本次没有网络下载。原始结果留在隔离根的 `license-tree-<target>.txt`、`license-metadata-<target>.json` 及对应 `.err`。该临时根可被系统清理，仓库 JSON 和下述方法用于复核；先前 Windows 图下载情况见探针证据。

```sh
root=/tmp/pion-gpui-p0.c2w4nWKX
cd "$root/project"
E=(env -i HOME="$root/home" TMPDIR="$root/tmp" CARGO_HOME="$root/cargo"
   RUSTUP_HOME="$root/rustup" CARGO_TARGET_DIR="$root/target"
   PATH="$root/cargo/bin:/usr/bin:/bin" CARGO_NET_RETRY=0)
for target in x86_64-unknown-linux-gnu x86_64-pc-windows-msvc; do
  "${E[@]}" cargo tree --locked --offline --target "$target" -e normal,build \
    --prefix none --format '{p}' > "$root/license-tree-$target.txt" 2> "$root/license-tree-$target.err"
  "${E[@]}" cargo metadata --locked --offline --format-version 1 --filter-platform "$target" \
    > "$root/license-metadata-$target.json" 2> "$root/license-metadata-$target.err"
done
```

Cargo `tree` 节点以名称及精确版本去重，忽略 `(proc-macro)`、`(*)` 等后缀；逐项与 metadata 名称/版本关联，并核 lock 的 source、checksum。遇名称+版本重名、缺树节点、不同来源、缺 checksum 或锁 hash 改变立即失败，避免猜测映射。本次所有第三方来源均为 crates.io registry，匹配成功。保留在隔离根的生成脚本为 `license-report.py`，调用方式：`python3 "$root/license-report.py" "$REPO"`；脚本仅解析已保存的树、metadata、仓库锁并生成上述两份 JSON。复核脚本和输出时使用 Python 3.11+（`tomllib`），不读取用户 Cargo 配置或凭据。

隔离目录脚本如已清理，可在仓库根目录用以下代码从上面的原始输出重建。指定 `root` 指向保留的隔离根；若原始输出也已清理，先按上述命令重新生成。代码重写两份清单，先备份本地人工修改。

```sh
python3 - <<'PY'
import collections, hashlib, json, pathlib, re, tomllib
root = pathlib.Path('/tmp/pion-gpui-p0.c2w4nWKX')
repo = pathlib.Path.cwd()
lock_bytes = (repo / 'tests/fixtures/gpui-p0-probe/Cargo.lock').read_bytes()
lock_hash = hashlib.sha256(lock_bytes).hexdigest()
assert lock_hash == '88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd'
locked = {}
for p in tomllib.loads(lock_bytes.decode())['package']:
    key = p['name'], p['version']
    assert key not in locked, key
    locked[key] = p
for target, label in [('x86_64-unknown-linux-gnu', 'linux'), ('x86_64-pc-windows-msvc', 'windows')]:
    metadata = json.loads((root / f'license-metadata-{target}.json').read_text())
    ids = set()
    for line in (root / f'license-tree-{target}.txt').read_text().splitlines():
        m = re.fullmatch(r'([^ ]+) v([^ ]+)(?: .*)?', line)
        assert m, line
        ids.add(m.groups())
    packages = {}
    for p in metadata['packages']:
        key = p['name'], p['version']
        assert key not in packages, key
        packages[key] = p
    assert ids <= packages.keys(), ids - packages.keys()
    entries = []
    for key in sorted(ids):
        p, lock = packages[key], locked[key]
        assert p['source'] == lock.get('source'), key
        if p['source'] is None:
            assert key == ('pion-gpui-p0-probe', '0.1.0')
            continue
        assert p['source'] == 'registry+https://github.com/rust-lang/crates.io-index'
        assert lock.get('checksum'), key
        entries.append({'name': p['name'], 'version': p['version'], 'source': p['source'],
                        'checksum_sha256': lock['checksum'], 'license': p['license'],
                        'license_file': p['license_file']})
    counts = collections.Counter(p['license'] if p['license'] is not None else '<missing>' for p in entries)
    report = {'target': target, 'host': 'x86_64-unknown-linux-gnu',
              'scope': 'cargo tree --locked --offline --target TARGET -e normal,build',
              'lock_sha256': lock_hash, 'root_excluded': 'pion-gpui-p0-probe 0.1.0',
              'third_party_packages': len(entries), 'license_declarations': dict(sorted(counts.items())),
              'packages': entries}
    path = repo / f'tests/fixtures/gpui-p0-probe/licenses-{label}.json'
    path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + '\n')
PY
```

可直接审查清单与旧式斜线条目：

```sh
python3 - <<'PY'
import json
for target in ('linux', 'windows'):
    with open(f'tests/fixtures/gpui-p0-probe/licenses-{target}.json') as f:
        report = json.load(f)
    print(target, report['third_party_packages'], report['license_declarations'])
    for p in report['packages']:
        if '/' in (p['license'] or ''):
            print(p['name'], p['version'], p['license'])
PY
```

仅运行了上述离线解析与静态文件检查；本次未运行构建、测试、GUI、认证、用户数据或模型请求。先前 Linux 定向 check/test 的范围和 Windows 未编译状态详见探针证据。
