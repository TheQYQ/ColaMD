[CmdletBinding()]
param(
    [string]$OutputDir = (Join-Path ([IO.Path]::GetTempPath()) 'sodamd-bench\corpus'),
    [int]$Seed = 20261223,
    [int]$WorkspaceFiles = 1000
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'
[Threading.Thread]::CurrentThread.CurrentCulture = [Globalization.CultureInfo]::InvariantCulture
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)

# Benchmark artifacts are deliberately kept outside the repository.
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$root = [IO.Path]::GetFullPath($OutputDir)
$sep = [IO.Path]::DirectorySeparatorChar
$rootWithSep = $root.TrimEnd($sep) + $sep
$repoWithSep = $repoRoot.TrimEnd($sep) + $sep
if ($root -eq $repoRoot -or $rootWithSep.StartsWith($repoWithSep, [StringComparison]::OrdinalIgnoreCase)) {
    throw "OutputDir must be outside the repository so generated corpora are never committed: $root"
}
if ($root -eq ([IO.Path]::GetPathRoot($root)).TrimEnd($sep)) {
    throw "OutputDir must not be a drive root: $root"
}

$filesDir = Join-Path $root 'files'
$workspaceName = "workspace-$WorkspaceFiles"
$workspaceDir = Join-Path $root $workspaceName
[IO.Directory]::CreateDirectory($filesDir) | Out-Null
[IO.Directory]::CreateDirectory($workspaceDir) | Out-Null

function Get-Sha256Hex([byte[]]$Bytes) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        return ([BitConverter]::ToString($sha.ComputeHash($Bytes))).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}

$sha128 = [Security.Cryptography.SHA256]::Create()
try {
    $tableTemplate = @'
### {{N}}.2 表格 / Table

| 指标 | 说明 | 目标 | 备注 |
| :--- | :--- | ---: | :---: |
| 启动耗时 | 进程启动到主窗口可见 | T{{VA}} ms | 近似值 |
| 空闲内存 | 主窗口稳定后的工作集 | M{{VB}} MiB | 操作系统口径 |
| 文档大小 | UTF-8 字节数（无 BOM） | {{LABEL}} | 精确填充 |
| 解析路径 | pulldown-cmark + syntect | 首帧 | 调试构建 |

'@

    $sectionTemplate = @'
## {{N}}. 基准章节：编辑器启动与排版 / Benchmark Section {{N}}

第 {{N}} 节用中英文混合段落模拟真实技术文档。编辑器在启动时需要读取文件、识别编码、提取大纲，并在首帧把 Markdown 源码解析为语义片段，再交给排版与绘制。这一段包含**粗体**、*斜体*、`inline_code`、[项目链接](https://example.com/sodamd/{{N}}) 与行内公式 $E = mc^2$，用来覆盖常见的行内样式。{{EN_NOTE}}

Section {{N}} mixes prose, lists, tables, code and math so every prefix of the file looks like a real document. Deterministic seed {{SEED}} selects variants; the byte target is fixed and verified after writing.

### {{N}}.1 清单与任务 / Lists and tasks

- 无序列表项 A{{VA}}：读取磁盘文件并保留原始换行符。
- 无序列表项 B{{VB}}：解析标题、列表、引用与围栏代码块。
  - 嵌套项：在表格出现时切换到分段视图。
  - 嵌套项：保持光标所在行的 Markdown 源码可见。
- 无序列表项 C{{VC}}：首帧完成中文与 English 混排的布局。

1. 有序步骤一：定位文件并加载配置。
2. 有序步骤二：解析并缓存语义 spans。
3. 有序步骤三：绘制首帧并显示主窗口。

- [x] 任务项（已完成）：记录文件字节数与 SHA-256。
- [ ] 任务项（待办）：在 release profile 下复测同一脚本。
- [ ] 任务项（待办）：补充输入延迟与滚动帧率埋点。

{{TABLE}}
### {{N}}.3 代码 / Code

```rust
// Section {{N}}: syntax highlighting runs over fenced code during the first frame.
fn section_{{N}}(input: &str) -> usize {
    let mut bytes = 0usize;
    for line in input.lines() {
        bytes += line.len();
    }
    bytes.max({{VA}})
}
```

```json
{
  "section": {{N}},
  "seed": {{SEED}},
  "target": "{{LABEL}}",
  "features": ["markdown", "highlight", "math", "table"]
}
```

### {{N}}.4 公式与引用 / Math and quotes

$$
\int_0^1 x^{ {{N}} } \, dx = \frac{1}{ {{N}} + 1}, \qquad
A = \begin{pmatrix} {{VA}} & {{VB}} \\ {{VC}} & {{N}} \end{pmatrix}
$$

> 引用段落：可测量的基线比漂亮的数字更重要。
> A baseline is a contract: same binary, same corpus, same method, same honesty.

---

'@

    $specs = @(
        @{ Name = 'bench-100kb.md'; Label = '100KB'; TargetBytes = 102400 },
        @{ Name = 'bench-1mb.md';   Label = '1MB';   TargetBytes = 1048576 },
        @{ Name = 'bench-2.5mb.md'; Label = '2.5MB'; TargetBytes = 2621440 },
        @{ Name = 'bench-5mb.md';   Label = '5MB';   TargetBytes = 5242880 }
    )

    $manifestPath = Join-Path $root 'manifest.csv'
    $manifest = New-Object System.Text.StringBuilder
    [void]$manifest.AppendLine('kind,relative_path,target_bytes,actual_bytes,sha256')

    Write-Host ("Corpus output: {0}" -f $root)
    Write-Host ("Seed: {0}; workspace files: {1}" -f $Seed, $WorkspaceFiles)

    # Build a large doc from numbered rich sections. Every 4th section carries a
    # GFM table, giving roughly one table per 8-10 KiB of text like a real handbook.
    $intro = "`n`n<!-- benchmark filler: ASCII only, pads to the exact target byte count -->`n`n"
    $fillerUnit = "This appendix paragraph pads the corpus to its exact target size using deterministic ASCII sentences.`n"
    foreach ($spec in $specs) {
        $label = $spec.Label
        $target = [int]$spec.TargetBytes
        $path = Join-Path $filesDir $spec.Name
        $sb = New-Object System.Text.StringBuilder
        $header = @"
# SodaMD 合成基准语料：$label

> 本文件由 scripts/bench/New-BenchCorpus.ps1 确定性生成（seed=$Seed），不属于仓库内容；目标大小 $target 字节（$label，1KB=1024 字节）。结构覆盖中英文标题、段落、列表、任务列表、表格、围栏代码块、公式、引用与链接。

"@
        $header += "`n"
        [void]$sb.Append($header)
        $used = $Utf8NoBom.GetByteCount($header)
        $n = 0
        while ($true) {
            $n++
            $va = (($n * 37 + $Seed) % 900) + 100
            $vb = (($n * 53 + $Seed) % 900) + 100
            $vc = (($n * 71 + $Seed) % 900) + 100
            $enNote = 'The quick brown fox jumps over the lazy dog while the editor lays out wrapped lines.'
            $tableBlock = ''
            if (($n % 4) -eq 0) {
                $tableBlock = $tableTemplate.Replace('{{N}}', "$n").Replace('{{VA}}', "$va").Replace('{{VB}}', "$vb").Replace('{{LABEL}}', $label) + "`n"
            }
            $section = $sectionTemplate.Replace('{{N}}', "$n").Replace('{{VA}}', "$va").Replace('{{VB}}', "$vb").Replace('{{VC}}', "$vc").Replace('{{SEED}}', "$Seed").Replace('{{LABEL}}', $label).Replace('{{EN_NOTE}}', $enNote).Replace('{{TABLE}}', $tableBlock)
            $section += "`n"
            $secBytes = $Utf8NoBom.GetByteCount($section)
            # Keep room for the ASCII appendix paragraph (at least ~512 bytes).
            if (($used + $secBytes) -gt ($target - 512)) { break }
            [void]$sb.Append($section)
            $used += $secBytes
        }

        $tail = $target - $used
        if ($tail -ge ($intro.Length + 4)) {
            [void]$sb.Append($intro)
            $textLen = $tail - $intro.Length
            $body = New-Object System.Text.StringBuilder
            while (($body.Length + $fillerUnit.Length) -le ($textLen - 2)) {
                [void]$body.Append($fillerUnit)
            }
            $need = $textLen - $body.Length
            [void]$body.Append(('x' * ($need - 1)) + "`n")
            [void]$sb.Append($body.ToString())
        } elseif ($tail -eq 1) {
            [void]$sb.Append("`n")
        } elseif ($tail -ge 2) {
            [void]$sb.Append("`n" + (' ' * ($tail - 2)) + "`n")
        }

        $bytes = $Utf8NoBom.GetBytes($sb.ToString())
        if ($bytes.Length -ne $target) {
            throw ("Size mismatch for {0}: expected {1}, got {2}" -f $spec.Name, $target, $bytes.Length)
        }
        [IO.File]::WriteAllBytes($path, $bytes)
        # Verify what actually reached disk, not just the in-memory buffer.
        $onDisk = [IO.File]::ReadAllBytes($path)
        if ($onDisk.Length -ne $target) {
            throw ("On-disk size mismatch for {0}: expected {1}, got {2}" -f $spec.Name, $target, $onDisk.Length)
        }
        $hash = ([BitConverter]::ToString($sha128.ComputeHash($onDisk))).Replace('-', '').ToLowerInvariant()
        [void]$manifest.AppendLine(("file,files/{0},{1},{2},{3}" -f $spec.Name, $target, $onDisk.Length, $hash))
        Write-Host ("  files/{0}: target={1} actual={2} sections={3} sha256={4}" -f $spec.Name, $target, $onDisk.Length, $n, $hash)
    }

    # Workspace of many small notes: exercises folder listing and the sidebar
    # without opening any file. Re-running replaces only note-*.md files we own.
    if ([IO.Directory]::Exists($workspaceDir)) {
        foreach ($old in [IO.Directory]::GetFiles($workspaceDir, 'note-*.md')) {
            [IO.File]::Delete($old)
        }
    }
    $topics = @('启动基线', '编辑器布局', '文件树', '语法高亮', '数学公式', '表格编辑', '主题系统', '导出流程')
    $noteTemplate = @'
# 笔记 {{IDX}}：{{TOPIC}}

这是目录工作区中的第 {{IDX}} 篇 Markdown 笔记（共 {{COUNT}} 篇）。文件用于测量打开包含大量文档的目录时的启动耗时与内存；内容由固定种子生成，不依赖网络或本地图片。English sentence for mixed-script shaping and word counting.

## 今日记录

- 记录一：整理{{TOPIC}}的要点与待办。
- 记录二：检查标题、列表、代码块和行内公式 $a^2 + b^2 = c^2$。
  - 子项：保持 Markdown 源码往返一致。
- 记录三：链接到 [SodaMD 文档](https://example.com/notes/{{IDX}})。

1. 第一步：阅读并标注。
2. 第二步：更新表格与结论。

- [x] 已完成的检查项。
- [ ] 待确认的跟进项。

| 项目 | 状态 | 数值 |
| :--- | :---: | ---: |
| 笔记编号 | 已归档 | {{IDX}} |
| 优先级 | 普通 | {{P}} |

```rust
fn note_{{IDX}}() -> usize {
    {{IDX}}
}
```

> 保持基线可重复：同样的二进制、同样的语料、同样的方法。

'@
    $workspaceBytes = [long]0
    for ($i = 1; $i -le $WorkspaceFiles; $i++) {
        $idx = $i.ToString('0000')
        $topic = $topics[($i - 1) % $topics.Count]
        $p = (($i * 13 + $Seed) % 5) + 1
        $text = $noteTemplate.Replace('{{IDX}}', $idx).Replace('{{TOPIC}}', $topic).Replace('{{COUNT}}', "$WorkspaceFiles").Replace('{{P}}', "$p")
        $bytes = $Utf8NoBom.GetBytes($text)
        $name = "note-$idx.md"
        $path = Join-Path $workspaceDir $name
        [IO.File]::WriteAllBytes($path, $bytes)
        $workspaceBytes += $bytes.Length
        $hash = ([BitConverter]::ToString($sha128.ComputeHash($bytes))).Replace('-', '').ToLowerInvariant()
        [void]$manifest.AppendLine(("workspace,{0}/{1},,{2},{3}" -f $workspaceName, $name, $bytes.Length, $hash))
    }

    $mdCount = ([IO.Directory]::GetFiles($workspaceDir, '*.md')).Count
    if ($mdCount -ne $WorkspaceFiles) {
        throw ("Workspace count mismatch: expected {0}, found {1} .md files in {2}" -f $WorkspaceFiles, $mdCount, $workspaceDir)
    }
    # Verify every workspace file's size on disk against the bytes we generated.
    $diskBytes = [long]0
    foreach ($f in [IO.Directory]::GetFiles($workspaceDir, '*.md')) {
        $diskBytes += (New-Object IO.FileInfo($f)).Length
    }
    if ($diskBytes -ne $workspaceBytes) {
        throw ("Workspace byte total mismatch: expected {0}, on disk {1}" -f $workspaceBytes, $diskBytes)
    }

    [IO.File]::WriteAllText($manifestPath, $manifest.ToString(), $Utf8NoBom)
    Write-Host ("  {0}: {1} .md files, total_bytes={2} (per-file manifest: manifest.csv)" -f $workspaceName, $mdCount, $diskBytes)
    Write-Host ("OK: 4 exact-size Markdown files + {0}-file directory generated at {1}" -f $WorkspaceFiles, $root)
    exit 0
} finally {
    $sha128.Dispose()
}
