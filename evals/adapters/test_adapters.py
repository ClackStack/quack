"""Offline adapter/collector regressions. Run with unittest discovery."""

import importlib.util
import json
import os
import shlex
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest.mock import patch

import preflight
import quack_adapter as adapter
import quack_usage as usage


class AdapterTests(unittest.TestCase):
    def test_benchmark_routes_map_to_quack_providers(self):
        for supplied, expected in [
            (None, "fireworks/accounts/fireworks/models/kimi-k3"),
            ("kimi-k3", "fireworks/accounts/fireworks/models/kimi-k3"),
            ("fireworks_ai/accounts/fireworks/models/kimi-k3", "fireworks/accounts/fireworks/models/kimi-k3"),
            ("openai/fireworks_ai/accounts/fireworks/models/kimi-k3", "fireworks/accounts/fireworks/models/kimi-k3"),
            ("together_ai/moonshotai/Kimi-K3", "together/moonshotai/Kimi-K3"),
            ("hf/Qwen/Qwen3-Coder-480B-A35B-Instruct", "huggingface/Qwen/Qwen3-Coder-480B-A35B-Instruct"),
            ("openai/gpt-6.2-sol", "openai/gpt-6.2-sol"),
            ("charm-hyper/kimi-k3", "charm-hyper/kimi-k3"),
        ]:
            with self.subTest(route=supplied):
                self.assertEqual(adapter.quack_model(supplied), expected)

    def test_custom_base_url_routes_through_harbor_provider(self):
        self.assertEqual(
            adapter.quack_model("openai/Qwen/Qwen3-Coder", base_url="http://127.0.0.1:4000/v1"),
            "harbor/Qwen/Qwen3-Coder",
        )
        toml_text = adapter.render_proxy_provider_toml(
            "http://127.0.0.1:4000/v1/",
            "Qwen/Qwen3-Coder",
            context_window=131072,
            reasoning_effort="high",
        )
        self.assertIn('base_url = "http://127.0.0.1:4000/v1"', toml_text)
        self.assertIn('api_key = { env = "OPENAI_API_KEY" }', toml_text)
        self.assertIn("context_window = 131072", toml_text)
        self.assertIn('reasoning = { effort = "high" }', toml_text)

    def test_proxy_env_does_not_require_named_provider_key(self):
        with patch.dict(os.environ, {"OPENAI_BASE_URL": "http://proxy.local/v1", "OPENAI_API_KEY": "tok"}, clear=True):
            env = adapter.quack_env("custom-org/custom-model")
        self.assertEqual(env["OPENAI_API_KEY"], "tok")
        self.assertTrue(env["QUACK_CONFIG_DIR"].startswith("/logs/agent/"))

    def test_only_the_selected_providers_credential_is_forwarded(self):
        with patch.dict(os.environ, {"FIREWORKS_API_KEY": "test-fireworks", "CHARM_API_KEY": "test-charm"}, clear=True):
            env = adapter.quack_env("kimi-k3")
        self.assertEqual(env["FIREWORKS_API_KEY"], "test-fireworks")
        self.assertNotIn("CHARM_API_KEY", env)
        self.assertTrue(env["QUACK_DATA_DIR"].startswith("/logs/agent/"))

    def test_runner_injected_credentials_are_kept(self):
        with patch.dict(os.environ, {}, clear=True):
            env = adapter.quack_env("kimi-k3", {"FIREWORKS_API_KEY": "runta-secret-stub"})
        self.assertEqual(env["FIREWORKS_API_KEY"], "runta-secret-stub")

    def test_missing_key_fails_before_model_execution(self):
        with patch.dict(os.environ, {}, clear=True), patch("quack_adapter.os.path.exists", return_value=False):
            with self.assertRaisesRegex(RuntimeError, "FIREWORKS_API_KEY"):
                adapter.quack_env("kimi-k3")

    def test_provider_allowlist_matches_the_model(self):
        provider = adapter.quack_model("fireworks_ai/accounts/fireworks/models/kimi-k3").split("/", 1)[0]
        self.assertEqual(adapter.PROVIDERS[provider][1], "api.fireworks.ai")

    def test_command_quoting_and_exit_status(self):
        if os.name == "nt":
            self.skipTest("the benchmark wrapper runs in Linux containers")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary = root / "fake quack"
            args_file = root / "args.json"
            binary.write_text("#!/bin/sh\nprintf '%s\\n' \"$@\" > " + shlex.quote(str(args_file)) + "\nexit 7\n")
            binary.chmod(0o755)
            prompt = root / "prompt"
            prompt.write_text("synthetic task")
            with patch.multiple(adapter, BIN=str(binary), AGENT_LOGS=root / "logs", PROMPT=str(prompt)), patch.dict(os.environ, {}, clear=True):
                result = subprocess.run(
                    ["bash", "-c", adapter.quack_command("kimi-k3", reasoning_effort="high")],
                    capture_output=True,
                )
            self.assertEqual(result.returncode, 7)
            args = args_file.read_text().splitlines()
            self.assertIn('model.small=""', args)
            self.assertIn("agent.max_steps=500", args)
            self.assertIn("sandbox.mode=off", args)
            self.assertIn("network.secret_guard=off", args)
            self.assertIn("sessions.checkpoints=false", args)
            self.assertIn("tools.keep_background_on_exit=true", args)
            self.assertIn("tools.default_timeout_secs=300", args)
            self.assertIn("--reasoning-effort", args)
            self.assertIn("high", args)
            self.assertIn("--atif", args)
            self.assertNotIn("--profile", args, "auto profile lets quack choose validated family profiles")
            self.assertIn("quack exit code: 7", (root / "logs/quack.log").read_text())

    def test_explicit_profile_and_edit_format_override_auto(self):
        cmd = adapter.quack_command("kimi-k3", profile="generic", edit_format="hashline")
        self.assertIn("--profile generic", cmd)
        self.assertIn("tools.edit_format=hashline", cmd)

    def test_install_template_renders_pinned_and_latest_releases(self):
        pinned = adapter.render_install_script("0.5.0")
        self.assertIn('version="0.5.0"', pinned)
        self.assertIn("quack-${target}.tar.gz", pinned)
        self.assertIn("SHA256SUMS", pinned)
        latest = adapter.render_install_script()
        self.assertIn('version=""', latest)

    def test_nonpositive_limit_is_rejected(self):
        with patch.dict(os.environ, {"QUACK_EVAL_MAX_STEPS": "0"}):
            with self.assertRaises(ValueError):
                adapter.quack_command("kimi-k3")


class PreflightTests(unittest.TestCase):
    def test_worktree_shadows_an_enclosing_git_root(self):
        with tempfile.TemporaryDirectory() as directory:
            outer = Path(directory).resolve() / "checkout"
            preflight.init_worktree(outer)
            work = outer / "work"
            preflight.init_worktree(work)
            root = subprocess.check_output(["git", "rev-parse", "--show-toplevel"], cwd=work, text=True)
            self.assertEqual(Path(root.strip()), work)

    def test_session_cwd_must_match_the_fixture(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            work = root / "work"
            logs = root / "logs"
            log = logs / "quack-data/sessions/project/session/events.jsonl"
            log.parent.mkdir(parents=True)
            with self.assertRaisesRegex(RuntimeError, "Expected session cwd"):
                preflight.verify_session_cwd(logs, work)
            log.write_text(json.dumps({"t": "session_start", "cwd": str(root)}) + "\n")
            with self.assertRaisesRegex(RuntimeError, "Expected session cwd"):
                preflight.verify_session_cwd(logs, work)
            log.write_text(json.dumps({"t": "session_start", "cwd": str(work)}) + "\n")
            preflight.verify_session_cwd(logs, work)


class UsageTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.log = self.root / "quack-data/sessions/project/session/events.jsonl"
        self.log.parent.mkdir(parents=True)

    def write(self, records):
        self.log.write_text("\n".join(json.dumps(r) for r in records) + "\n")

    def call(self, kind="usage", **extra):
        return {"t": kind, "usage": {"prompt_tokens": 100, "cached_prompt_tokens": 40,
                "completion_tokens": 20}, "cost": 0.1, **extra}

    def test_agents_and_summaries_count_exactly_once(self):
        self.write([
            {"t": "request_start"}, self.call(),
            {"t": "agent_request_start", "agent": "explore-1"},
            self.call("agent_usage", agent="explore-1"),
            {"t": "request_start"}, self.call(), {"t": "compaction"},
        ])
        child = self.log.parent / "agents/explore-1.jsonl"
        child.parent.mkdir()
        child.write_text(json.dumps(self.call()))
        result = usage.session_usage(self.root)
        self.assertEqual((result["n_input_tokens"], result["n_cache_tokens"], result["n_agent_steps"]), (300, 120, 3))
        self.assertAlmostEqual(result["cost_usd"], 0.3)
        self.assertEqual(result["summarization_count"], 1)
        self.assertEqual(usage.details(self.root), {"calls": 3, "first_input": 100, "first_cached": 40})

    def test_killed_request_keeps_complete_totals_unknown(self):
        self.write([{"t": "request_start"}, self.call(), {"t": "request_start"}])
        result = usage.session_usage(self.root)
        self.assertIsNone(result["n_input_tokens"])
        self.assertIsNone(result["cost_usd"])
        self.assertEqual(result["metadata"]["unreported_calls"], 1)
        self.assertEqual(result["metadata"]["observed_tokens"]["input"], 100)

    def test_missing_first_call_usage_is_not_replaced_by_a_later_call(self):
        self.write([{"t": "usage", "usage": None}, self.call()])
        self.assertEqual(usage.details(self.root), {"calls": 2, "first_input": None, "first_cached": None})

    def test_unknown_cache_is_not_zero(self):
        call = self.call()
        del call["usage"]["cached_prompt_tokens"]
        self.write([call])
        self.assertIsNone(usage.session_usage(self.root)["n_cache_tokens"])
        self.assertIsNone(usage.details(self.root)["first_cached"])

    def test_partial_final_line_is_ignored(self):
        self.write([self.call()])
        with self.log.open("a") as handle:
            handle.write('{"t":"usage"')
        self.assertEqual(usage.details(self.root)["calls"], 1)

    def test_collector_extension_preserves_other_harnesses_and_is_idempotent(self):
        self.write([self.call()])
        collector = types.SimpleNamespace(
            extract_usage_details=lambda *_: "original details",
            extract_usage_totals=lambda *_: "original totals",
        )
        usage.register(collector)
        usage.register(collector)
        self.assertEqual(collector.extract_usage_details(self.root, "quack")["first_cached"], 40)
        self.assertEqual(collector.extract_usage_totals(self.root, "quack"), (100, 40, 0, 20))
        self.assertEqual(collector.extract_usage_details(self.root, "codex"), "original details")
        self.assertEqual(collector.extract_usage_totals(self.root, "codex"), "original totals")

    def test_preparation_script_installs_a_working_extension_once(self):
        scripts = self.root / "scripts"
        scripts.mkdir()
        collector = scripts / "usage_details.py"
        collector.write_text('def extract_usage_details(*args): return "original"\ndef extract_usage_totals(*args): return None\n')
        prepare = Path(__file__).with_name("prepare-frontierharness.py")
        for _ in range(2):
            subprocess.run([sys.executable, str(prepare), "--scripts", str(scripts)], check=True)
        self.assertEqual(collector.read_text().count("# quack usage extension"), 1)
        self.assertTrue(collector.with_suffix(".py.quack-original").exists())
        spec = importlib.util.spec_from_file_location("test_collector", collector)
        module = importlib.util.module_from_spec(spec)
        with patch.dict(sys.modules, {spec.name: module}):
            spec.loader.exec_module(module)
        self.write([self.call()])
        self.assertEqual(module.extract_usage_details(self.root, "quack")["first_cached"], 40)

    def test_atif_fallback_exports_steps_observations_and_subagent_refs(self):
        self.write([
            {"t": "session_start", "ts": "2026-12-22T00:00:00Z", "version": "0.9.0", "model": "harbor/kimi-k3", "profile": "kimi-code", "reasoning_effort": "high"},
            {"t": "message", "ts": "2026-12-22T00:00:01Z", "message": {"role": "user", "content": "fix it"}},
            {"t": "request_start", "ts": "2026-12-22T00:00:01Z"},
            self.call(),
            {"t": "message", "ts": "2026-12-22T00:00:02Z", "message": {"role": "assistant", "content": "working", "reasoning": "plan", "tool_calls": [{"id": "c1", "name": "task", "arguments": "{\"agent\":\"explore\"}"}]}},
            {"t": "agent", "ts": "2026-12-22T00:00:02Z", "id": "explore-1", "agent": "explore", "call_id": "c1", "model": "harbor/kimi-k3"},
            {"t": "message", "ts": "2026-12-22T00:00:03Z", "message": {"role": "tool", "call_id": "c1", "content": "found it"}},
        ])
        child = self.log.parent / "agents/explore-1.jsonl"
        child.parent.mkdir()
        child.write_text("\n".join(json.dumps(r) for r in [
            {"t": "session_start", "ts": "2026-12-22T00:00:02Z", "agent": "explore", "model": "harbor/kimi-k3"},
            {"t": "message", "ts": "2026-12-22T00:00:02Z", "message": {"role": "user", "content": "search"}},
            {"t": "message", "ts": "2026-12-22T00:00:03Z", "message": {"role": "assistant", "content": "done"}},
        ]) + "\n")
        out = adapter.ensure_atif_trajectory(self.root)
        self.assertIsNotNone(out)
        doc = json.loads(out.read_text())
        self.assertEqual(doc["schema_version"], "ATIF-v1.6")
        self.assertEqual(doc["agent"]["name"], "quack")
        self.assertEqual(doc["agent"]["extra"]["reasoning_effort"], "high")
        self.assertEqual(doc["steps"][1]["tool_calls"][0]["tool_call_id"], "c1")
        obs = doc["steps"][1]["observation"]["results"][0]
        self.assertEqual(obs["source_call_id"], "c1")
        self.assertEqual(obs["subagent_trajectory_ref"][0]["trajectory_path"], "trajectory.subagent-explore-1.json")
        self.assertTrue((self.root / "trajectory.subagent-explore-1.json").is_file())
        self.assertEqual(doc["final_metrics"]["total_prompt_tokens"], 100)
        self.assertEqual(doc["final_metrics"]["total_cached_tokens"], 40)


if __name__ == "__main__":
    unittest.main()
