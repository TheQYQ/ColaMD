#!/usr/bin/env python3
"""Summarize a ColaMD startup CSV produced by Measure-ColamdStartup.ps1.

Standard library only. Medians use statistics.median; ranges are min..max.
Working-set values are reported in MiB (1024 * 1024 bytes).
Exit codes: 0 = summary written and all measured rows valid;
            2 = summary written but at least one measured row is invalid;
            1 = input error / no measured rows.
"""

from __future__ import annotations

import argparse
import csv
import json
import statistics
import sys
from pathlib import Path

SCENARIO_ORDER = ["empty", "file-100kb", "file-1mb", "file-2.5mb", "file-5mb", "dir-1000"]
MIB = 1024.0 * 1024.0
REQUIRED_COLUMNS = {
    "run_id",
    "phase",
    "scenario",
    "sample",
    "startup_ms",
    "startup_ok",
    "window_title_settled",
    "ready_ws_bytes",
    "ready_peak_ws_bytes",
    "ready_pagefile_bytes",
    "settled_ws_bytes",
    "settled_peak_ws_bytes",
    "settled_pagefile_bytes",
    "close_mode",
    "close_ms",
    "exit_code",
    "error",
}


def configure_stdout() -> None:
    try:
        sys.stdout.reconfigure(encoding="utf-8")
    except (AttributeError, ValueError):
        pass


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("csv_path", type=Path, help="startup-samples.csv written by Measure-ColamdStartup.ps1")
    parser.add_argument("--json", dest="json_path", type=Path, help="optional path for the machine-readable summary")
    parser.add_argument("--markdown", dest="markdown_path", type=Path, help="optional path for the Markdown table")
    return parser.parse_args()


def to_float(value: str) -> float:
    return float(value)


def to_mib(value: str) -> float:
    return float(int(value)) / MIB


def metric(values: list[float]) -> dict[str, float] | None:
    if not values:
        return None
    return {
        "median": round(statistics.median(values), 3),
        "min": round(min(values), 3),
        "max": round(max(values), 3),
    }


def fmt_range(stats: dict[str, float] | None, digits: int = 1) -> str:
    if stats is None:
        return "-"
    fmt = f"{{:.{digits}f}}"
    return f"{fmt.format(stats['median'])} [{fmt.format(stats['min'])}, {fmt.format(stats['max'])}]"


def build_markdown(summary: dict) -> str:
    lines = [
        "| 场景 | n | 启动耗时 ms：中位数 [最小, 最大] | ready 工作集 MiB：中位数 [最小, 最大] | settle 后工作集 MiB：中位数 [最小, 最大] | 峰值工作集 MiB：中位数 [最小, 最大] |",
        "|---|---:|---:|---:|---:|---:|",
    ]
    for item in summary["scenarios"]:
        lines.append(
            "| {scenario} | {n} | {startup} | {ready} | {settled} | {peak} |".format(
                scenario=item["scenario"],
                n=item["n_valid"],
                startup=fmt_range(item["startup_ms"]),
                ready=fmt_range(item["ready_ws_mib"]),
                settled=fmt_range(item["settled_ws_mib"]),
                peak=fmt_range(item["peak_ws_mib"]),
            )
        )
    lines.append("")
    lines.append(
        "Measured rows: {measured}; valid: {valid}; failures: {failures}; forced close (own child): {forced}.".format(
            measured=summary["measured_rows"],
            valid=summary["valid_rows"],
            failures=len(summary["failures"]),
            forced=summary["forced_close_count"],
        )
    )
    return "\n".join(lines) + "\n"


def main() -> int:
    configure_stdout()
    args = parse_args()
    if not args.csv_path.is_file():
        print(f"ERROR: CSV not found: {args.csv_path}", file=sys.stderr)
        return 1

    with args.csv_path.open("r", encoding="utf-8-sig", newline="") as handle:
        reader = csv.DictReader(handle)
        missing = REQUIRED_COLUMNS - set(reader.fieldnames or [])
        if missing:
            print(f"ERROR: CSV is missing columns: {', '.join(sorted(missing))}", file=sys.stderr)
            return 1
        rows = [row for row in reader if row.get("phase") == "measured"]

    if not rows:
        print("ERROR: no measured rows found in CSV", file=sys.stderr)
        return 1

    scenarios = []
    seen = []
    for row in rows:
        name = row["scenario"]
        if name not in seen:
            seen.append(name)
    ordered = [name for name in SCENARIO_ORDER if name in seen] + [name for name in seen if name not in SCENARIO_ORDER]

    failures = []
    close_modes: dict[str, int] = {}
    forced_close_count = 0
    run_ids = sorted({row["run_id"] for row in rows})

    for name in ordered:
        group = [row for row in rows if row["scenario"] == name]
        valid = []
        for row in group:
            mode = row.get("close_mode", "")
            close_modes[mode] = close_modes.get(mode, 0) + 1
            if mode.startswith("force-killed"):
                forced_close_count += 1
            exit_code = row.get("exit_code", "").strip()
            error_text = row.get("error", "").strip()
            if row.get("startup_ok", "").lower() != "true":
                failures.append({"scenario": name, "sample": row.get("sample", ""), "error": error_text or "startup failed"})
                continue
            if mode.startswith("force-killed"):
                failures.append({"scenario": name, "sample": row.get("sample", ""), "error": f"close failed: {mode}"})
                continue
            if exit_code != "0":
                failures.append({"scenario": name, "sample": row.get("sample", ""), "error": f"exit_code={exit_code or 'blank'}"})
                continue
            if error_text:
                failures.append({"scenario": name, "sample": row.get("sample", ""), "error": error_text})
                continue
            # Parsing must stay strict: a blank numeric cell is a corrupt row, not a zero.
            try:
                for key in (
                    "startup_ms",
                    "ready_ws_bytes",
                    "ready_peak_ws_bytes",
                    "settled_ws_bytes",
                    "settled_peak_ws_bytes",
                    "settled_pagefile_bytes",
                ):
                    if row[key].strip() == "":
                        raise ValueError(f"blank {key}")
                    to_float(row[key])
                valid.append(row)
            except (TypeError, ValueError) as exc:
                failures.append({"scenario": name, "sample": row.get("sample", ""), "error": f"invalid numeric cell: {exc}"})

        scenarios.append(
            {
                "scenario": name,
                "n_total": len(group),
                "n_valid": len(valid),
                "startup_ms": metric([to_float(row["startup_ms"]) for row in valid]),
                "ready_ws_mib": metric([to_mib(row["ready_ws_bytes"]) for row in valid]),
                "settled_ws_mib": metric([to_mib(row["settled_ws_bytes"]) for row in valid]),
                "peak_ws_mib": metric([to_mib(row["settled_peak_ws_bytes"]) for row in valid]),
                "ready_commit_mib": metric([to_mib(row["ready_pagefile_bytes"]) for row in valid]),
                "settled_commit_mib": metric([to_mib(row["settled_pagefile_bytes"]) for row in valid]),
                "close_ms": metric([to_float(row["close_ms"]) for row in valid if row.get("close_ms", "").strip() != ""]),
                "titles_settled": sorted({row.get("window_title_settled", "") for row in valid}),
            }
        )

    summary = {
        "source_csv": str(args.csv_path),
        "run_ids": run_ids,
        "measured_rows": len(rows),
        "valid_rows": sum(item["n_valid"] for item in scenarios),
        "failures": failures,
        "close_modes": close_modes,
        "forced_close_count": forced_close_count,
        "windows_sampled": sorted({row["window_title_settled"] for row in rows if row.get("window_title_settled")}),
        "scenarios": scenarios,
    }

    markdown = build_markdown(summary)
    print(markdown)
    if args.json_path:
        args.json_path.write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    if args.markdown_path:
        args.markdown_path.write_text(markdown, encoding="utf-8")
    return 0 if not failures else 2


if __name__ == "__main__":
    raise SystemExit(main())
