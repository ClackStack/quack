"""Read retained quack usage once and export ATIF-v1.6 trajectories from session logs."""

import json
import re
from pathlib import Path

ATIF_SCHEMA_VERSION = "ATIF-v1.6"


def _read_jsonl(path: Path) -> list[dict]:
    events = []
    for line in path.read_text(errors="replace").splitlines():
        try:
            rec = json.loads(line)
        except ValueError:
            continue
        if isinstance(rec, dict):
            events.append(rec)
    return events


def session_files(logs_dir: Path) -> list[Path]:
    root = Path(logs_dir) / "quack-data" / "sessions"
    return sorted(root.glob("*/*/events.jsonl"))


def sessions(logs_dir: Path):
    for path in session_files(logs_dir):
        yield _read_jsonl(path)


def records(logs_dir: Path) -> list[dict]:
    calls = []
    # Sub-agent usage is mirrored into events.jsonl; reading agents/*.jsonl doubles it.
    for events in sessions(logs_dir):
        pending = {}
        for rec in events:
            kind = rec.get("t")
            key = rec.get("agent") if kind in ("agent_request_start", "agent_usage") else None
            if kind in ("request_start", "agent_request_start"):
                pending[key] = len(calls)
                calls.append({"agent": key, "usage": None})
            elif kind in ("usage", "agent_usage"):
                index = pending.pop(key, None)
                if index is None:
                    calls.append(rec)
                else:
                    calls[index] = rec
    return calls


def details(logs_dir: Path) -> dict:
    calls = records(logs_dir)
    first = (calls[0].get("usage") or {}) if calls else {}
    return {
        "calls": len(calls),
        "first_input": first.get("prompt_tokens"),
        "first_cached": first.get("cached_prompt_tokens"),
    }


def session_usage(logs_dir: Path) -> dict | None:
    calls = records(logs_dir)
    if not calls:
        return None
    usages = [c["usage"] for c in calls if isinstance(c.get("usage"), dict)]
    complete = len(usages) == len(calls)
    cached = [u.get("cached_prompt_tokens") for u in usages]
    costs = [c.get("cost") for c in calls]
    priced = complete and all(isinstance(c, (int, float)) for c in costs)
    # Missing reports remain visible. Observed totals are diagnostic lower bounds.
    observed = {
        "input": sum(u.get("prompt_tokens", 0) for u in usages),
        "cached": sum(c for c in cached if isinstance(c, int)),
        "output": sum(u.get("completion_tokens", 0) for u in usages),
    }
    return {
        "n_input_tokens": observed["input"] if complete else None,
        "n_cache_tokens": observed["cached"] if complete and all(c is not None for c in cached) else None,
        "n_cache_write_tokens": sum(u.get("cache_write_tokens") or 0 for u in usages) if complete else None,
        "n_output_tokens": observed["output"] if complete else None,
        "cost_usd": sum(costs) if priced else None,
        "peak_context_tokens": max((u.get("prompt_tokens", 0) for u in usages), default=0),
        "n_agent_steps": len(calls),
        "summarization_count": sum(r.get("t") == "compaction" for events in sessions(logs_dir) for r in events),
        "metadata": {
            "model_calls": len(calls),
            "sub_agent_calls": sum(bool(c.get("agent")) for c in calls),
            "usage_reports": len(usages),
            "unreported_calls": len(calls) - len(usages),
            "unpriced_calls": sum(not isinstance(c, (int, float)) for c in costs),
            "observed_tokens": observed,
            **details(logs_dir),
        },
    }


def _parse_tool_args(raw: str) -> dict:
    try:
        parsed = json.loads(raw)
        if isinstance(parsed, dict):
            return parsed
        return {"value": parsed}
    except ValueError:
        return {"_raw": raw}


def _step_metrics_from_usage(rec: dict) -> dict | None:
    u = rec.get("usage")
    if not isinstance(u, dict):
        return None
    metrics: dict = {}
    if isinstance(u.get("prompt_tokens"), int):
        metrics["prompt_tokens"] = u["prompt_tokens"]
    if isinstance(u.get("completion_tokens"), int):
        metrics["completion_tokens"] = u["completion_tokens"]
    if isinstance(u.get("cached_prompt_tokens"), int):
        metrics["cached_tokens"] = u["cached_prompt_tokens"]
    cost = rec.get("cost")
    if isinstance(cost, (int, float)):
        metrics["cost_usd"] = float(cost)
    extra = {}
    if isinstance(u.get("cache_write_tokens"), int):
        extra["cache_write_tokens"] = u["cache_write_tokens"]
    if isinstance(u.get("reasoning_tokens"), int):
        extra["reasoning_tokens"] = u["reasoning_tokens"]
    if extra:
        metrics["extra"] = extra
    return metrics or None


def _build_atif_doc(
    events: list[dict],
    session_id: str,
    subagent_meta: dict | None = None,
    subagent_refs: dict[str, list[dict]] | None = None,
) -> dict:
    subagent_refs = subagent_refs or {}
    version = "unknown"
    model_name = (subagent_meta or {}).get("model")
    profile = None
    reasoning_effort = None
    cwd = None

    for r in events:
        kind = r.get("t")
        if kind == "session_start":
            if isinstance(r.get("version"), str) and r["version"]:
                version = r["version"]
            if isinstance(r.get("model"), str) and r["model"]:
                model_name = r["model"]
            if isinstance(r.get("profile"), str) and r["profile"]:
                profile = r["profile"]
            if isinstance(r.get("cwd"), str) and r["cwd"]:
                cwd = r["cwd"]
            if isinstance(r.get("reasoning_effort"), str) and r["reasoning_effort"]:
                reasoning_effort = r["reasoning_effort"]
        elif kind == "reasoning_effort":
            eff = r.get("effort")
            reasoning_effort = eff if isinstance(eff, str) and eff else None

    steps: list[dict] = []
    call_to_step: dict[str, int] = {}
    current_model = model_name
    pending_usage: dict | None = None

    req_starts = 0
    agent_req_starts = 0
    main_calls = 0
    agent_calls = 0
    usage_reports = 0
    prompt_total = 0
    completion_total = 0
    cached_total = 0
    saw_cached = False
    cache_write_total = 0
    saw_cache_write = False
    reasoning_total = 0
    saw_reasoning = False
    cost_total = 0.0
    priced_calls = 0
    compactions = 0

    def add_totals(rec: dict, is_agent: bool) -> None:
        nonlocal main_calls, agent_calls, usage_reports, prompt_total, completion_total
        nonlocal cached_total, saw_cached, cache_write_total, saw_cache_write
        nonlocal reasoning_total, saw_reasoning, cost_total, priced_calls
        if is_agent:
            agent_calls += 1
        else:
            main_calls += 1
        u = rec.get("usage")
        if isinstance(u, dict):
            usage_reports += 1
            prompt_total += int(u.get("prompt_tokens") or 0)
            completion_total += int(u.get("completion_tokens") or 0)
            if isinstance(u.get("cached_prompt_tokens"), int):
                saw_cached = True
                cached_total += u["cached_prompt_tokens"]
            if isinstance(u.get("cache_write_tokens"), int):
                saw_cache_write = True
                cache_write_total += u["cache_write_tokens"]
            if isinstance(u.get("reasoning_tokens"), int):
                saw_reasoning = True
                reasoning_total += u["reasoning_tokens"]
        c = rec.get("cost")
        if isinstance(c, (int, float)):
            priced_calls += 1
            cost_total += float(c)

    for r in events:
        kind = r.get("t")
        ts = r.get("ts") if isinstance(r.get("ts"), str) and r.get("ts") else None
        if kind == "session_context":
            text = r.get("text")
            if isinstance(text, str) and text.strip():
                step = {
                    "step_id": len(steps) + 1,
                    "source": "system",
                    "message": text,
                    "extra": {"session_context": True},
                }
                if ts:
                    step["timestamp"] = ts
                steps.append(step)
        elif kind == "model_switch":
            nxt = r.get("to") or r.get("model")
            if isinstance(nxt, str) and nxt:
                current_model = nxt
        elif kind == "request_start":
            req_starts += 1
        elif kind == "agent_request_start":
            agent_req_starts += 1
        elif kind == "usage":
            add_totals(r, is_agent=False)
            if not r.get("side"):
                pending_usage = _step_metrics_from_usage(r)
        elif kind == "agent_usage":
            add_totals(r, is_agent=True)
        elif kind == "compaction":
            compactions += 1
        elif kind == "message":
            msg = r.get("message")
            if not isinstance(msg, dict):
                continue
            role = msg.get("role")
            if role == "user":
                step = {
                    "step_id": len(steps) + 1,
                    "source": "user",
                    "message": msg.get("content") or "",
                }
                if ts:
                    step["timestamp"] = ts
                steps.append(step)
            elif role == "nudge":
                extra = {"steer": True, "steer_text": r["steer_text"]} if isinstance(r.get("steer_text"), str) else {"nudge": True}
                step = {
                    "step_id": len(steps) + 1,
                    "source": "user",
                    "message": msg.get("content") or "",
                    "extra": extra,
                }
                if ts:
                    step["timestamp"] = ts
                steps.append(step)
            elif role == "system":
                step = {
                    "step_id": len(steps) + 1,
                    "source": "system",
                    "message": msg.get("content") or "",
                }
                if ts:
                    step["timestamp"] = ts
                steps.append(step)
            elif role == "compaction":
                step = {
                    "step_id": len(steps) + 1,
                    "source": "system",
                    "message": msg.get("content") or "",
                    "is_copied_context": True,
                }
                if ts:
                    step["timestamp"] = ts
                steps.append(step)
            elif role == "assistant":
                step_idx = len(steps)
                step = {
                    "step_id": step_idx + 1,
                    "source": "agent",
                    "message": msg.get("content") or "",
                }
                if ts:
                    step["timestamp"] = ts
                if current_model:
                    step["model_name"] = current_model
                reasoning = msg.get("reasoning")
                if isinstance(reasoning, str) and reasoning.strip():
                    step["reasoning_content"] = reasoning
                tcs = msg.get("tool_calls") or []
                if isinstance(tcs, list) and tcs:
                    converted = []
                    for tc in tcs:
                        if not isinstance(tc, dict):
                            continue
                        cid = str(tc.get("id") or "")
                        call_to_step[cid] = step_idx
                        converted.append({
                            "tool_call_id": cid,
                            "function_name": str(tc.get("name") or ""),
                            "arguments": _parse_tool_args(str(tc.get("arguments") or "")),
                        })
                    if converted:
                        step["tool_calls"] = converted
                if pending_usage is not None:
                    step["metrics"] = pending_usage
                    pending_usage = None
                steps.append(step)
            elif role == "tool":
                cid = str(msg.get("call_id") or "")
                res: dict = {
                    "source_call_id": cid,
                    "content": msg.get("content") or "",
                }
                if cid in subagent_refs:
                    res["subagent_trajectory_ref"] = subagent_refs[cid]
                target = call_to_step.get(cid)
                if target is None:
                    for idx in range(len(steps) - 1, -1, -1):
                        if steps[idx].get("source") == "agent" and "tool_calls" in steps[idx]:
                            target = idx
                            break
                if target is not None:
                    steps[target].setdefault("observation", {"results": []})["results"].append(res)
                else:
                    step = {
                        "step_id": len(steps) + 1,
                        "source": "system",
                        "message": "",
                        "observation": {"results": [res]},
                    }
                    if ts:
                        step["timestamp"] = ts
                    steps.append(step)

    agent_extra = {}
    if profile:
        agent_extra["profile"] = profile
    if reasoning_effort:
        agent_extra["reasoning_effort"] = reasoning_effort
    if subagent_meta:
        agent_extra["subagent"] = subagent_meta.get("agent", "subagent")
        agent_extra["run_id"] = subagent_meta.get("id", "")

    agent_obj: dict = {"name": "quack", "version": version}
    if model_name:
        agent_obj["model_name"] = model_name
    if agent_extra:
        agent_obj["extra"] = agent_extra

    total_calls = max(main_calls + agent_calls, req_starts + agent_req_starts)
    fm: dict = {"total_steps": len(steps)}
    if usage_reports > 0:
        fm["total_prompt_tokens"] = prompt_total
        fm["total_completion_tokens"] = completion_total
    if saw_cached:
        fm["total_cached_tokens"] = cached_total
    if priced_calls > 0:
        fm["total_cost_usd"] = cost_total
    fm_extra = {}
    if total_calls > 0:
        fm_extra["model_calls"] = total_calls
    if agent_calls > 0:
        fm_extra["sub_agent_calls"] = agent_calls
    if compactions > 0:
        fm_extra["compaction_count"] = compactions
    if saw_cache_write:
        fm_extra["cache_write_tokens"] = cache_write_total
    if saw_reasoning:
        fm_extra["reasoning_tokens"] = reasoning_total
    if total_calls > usage_reports:
        fm_extra["unreported_calls"] = total_calls - usage_reports
    if fm_extra:
        fm["extra"] = fm_extra

    doc: dict = {
        "schema_version": ATIF_SCHEMA_VERSION,
        "session_id": session_id,
        "agent": agent_obj,
        "steps": steps,
        "final_metrics": fm,
    }
    if cwd:
        doc["extra"] = {"cwd": cwd}
    return doc


def export_atif_from_logs(logs_dir: Path, out_path: Path | None = None) -> Path | None:
    """Crash/timeout fallback: build ATIF-v1.6 trajectory.json from retained events.jsonl."""
    files = session_files(logs_dir)
    if not files:
        return None
    events_path = files[-1]
    session_dir = events_path.parent
    session_id = session_dir.name
    events = _read_jsonl(events_path)
    if not events:
        return None

    target = Path(out_path) if out_path else Path(logs_dir) / "trajectory.json"
    target.parent.mkdir(parents=True, exist_ok=True)
    stem = target.stem or "trajectory"
    subagent_refs: dict[str, list[dict]] = {}

    for r in events:
        if r.get("t") != "agent":
            continue
        sub_id = r.get("id")
        call_id = r.get("call_id")
        if not isinstance(sub_id, str) or not isinstance(call_id, str):
            continue
        child_log = session_dir / "agents" / f"{sub_id}.jsonl"
        if not child_log.is_file():
            continue
        child_events = _read_jsonl(child_log)
        if not child_events:
            continue
        safe_id = re.sub(r"[^A-Za-z0-9_-]", "_", sub_id)
        child_name = f"{stem}.subagent-{safe_id}.json"
        child_sid = f"{session_id}-{sub_id}"
        child_doc = _build_atif_doc(
            child_events,
            child_sid,
            subagent_meta={"id": sub_id, "agent": r.get("agent") or "subagent", "model": r.get("model")},
        )
        (target.parent / child_name).write_text(json.dumps(child_doc, indent=2) + "\n")
        subagent_refs.setdefault(call_id, []).append({
            "session_id": child_sid,
            "trajectory_path": child_name,
            "extra": {"agent": r.get("agent") or "subagent", "run_id": sub_id},
        })

    doc = _build_atif_doc(events, session_id, subagent_refs=subagent_refs)
    target.write_text(json.dumps(doc, indent=2) + "\n")
    return target


def register(usage_details) -> None:
    """Extend the frozen FrontierHarness collector without changing other harnesses."""
    # The collector normally passes file text to a registered parser. This extension
    # needs the directory to include every session and request-start marker.
    original = usage_details.extract_usage_details
    if getattr(original, "_quack", False):
        return

    def extract(agent_dir, harness):
        return details(agent_dir) if harness == "quack" else original(agent_dir, harness)

    extract._quack = True
    usage_details.extract_usage_details = extract
    original_totals = usage_details.extract_usage_totals

    def totals(agent_dir, harness):
        if harness != "quack":
            return original_totals(agent_dir, harness)
        usage = session_usage(agent_dir)
        if usage is None or usage["n_input_tokens"] is None:
            return None
        return tuple(usage[k] for k in (
            "n_input_tokens", "n_cache_tokens", "n_cache_write_tokens", "n_output_tokens",
        ))

    usage_details.extract_usage_totals = totals
