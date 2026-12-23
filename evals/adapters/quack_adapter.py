"""Benchmark adapter registering quack with Harbor (Harness Leaderboard) and Pier."""

import json
import os
import shlex
import tempfile
from pathlib import Path, PurePosixPath
from urllib.parse import urlparse

from quack_usage import export_atif_from_logs, session_usage

BIN = "/usr/local/bin/quack"
DEFAULTS = "/usr/local/share/quack/defaults"
# Both frameworks copy the container's /logs/agent to the trial's agent dir before
# populate_context_post_run, even after a timeout, so the log, trajectory, and session go there.
AGENT_LOGS = PurePosixPath("/logs/agent")
PROMPT = "/tmp/quack_instruction.txt"
INSTALL_TEMPLATE = Path(__file__).with_name("install-quack.sh.j2")
PROXY_PROVIDER_ID = "harbor"

# Hosted providers bundled in defaults/providers.d/: provider id -> (env var, default host).
PROVIDERS = {
    "alibaba": ("DASHSCOPE_API_KEY", "dashscope-intl.aliyuncs.com"),
    "anthropic": ("ANTHROPIC_API_KEY", "api.anthropic.com"),
    "baseten": ("BASETEN_API_KEY", "inference.baseten.co"),
    "cerebras": ("CEREBRAS_API_KEY", "api.cerebras.ai"),
    "charm-hyper": ("CHARM_API_KEY", "hyper.charm.land"),
    "chutes": ("CHUTES_API_KEY", "llm.chutes.ai"),
    "deepinfra": ("DEEPINFRA_API_KEY", "api.deepinfra.com"),
    "deepseek": ("DEEPSEEK_API_KEY", "api.deepseek.com"),
    "fireworks": ("FIREWORKS_API_KEY", "api.fireworks.ai"),
    "google": ("GEMINI_API_KEY", "generativelanguage.googleapis.com"),
    "groq": ("GROQ_API_KEY", "api.groq.com"),
    "huggingface": ("HF_TOKEN", "router.huggingface.co"),
    "hyperbolic": ("HYPERBOLIC_API_KEY", "api.hyperbolic.xyz"),
    "kimi-code": ("KIMI_API_KEY", "api.kimi.com"),
    "minimax": ("MINIMAX_API_KEY", "api.minimax.io"),
    "mistral": ("MISTRAL_API_KEY", "api.mistral.ai"),
    "moonshot": ("MOONSHOT_API_KEY", "api.moonshot.ai"),
    "nebius": ("NEBIUS_API_KEY", "api.studio.nebius.com"),
    "novita": ("NOVITA_API_KEY", "api.novita.ai"),
    "nvidia": ("NVIDIA_API_KEY", "integrate.api.nvidia.com"),
    "openai": ("OPENAI_API_KEY", "api.openai.com"),
    "opencode": ("OPENCODE_API_KEY", "opencode.ai"),
    "openrouter": ("OPENROUTER_API_KEY", "openrouter.ai"),
    "sambanova": ("SAMBANOVA_API_KEY", "api.sambanova.ai"),
    "scaleway": ("SCALEWAY_API_KEY", "api.scaleway.ai"),
    "siliconflow": ("SILICONFLOW_API_KEY", "api.siliconflow.com"),
    "synthetic": ("SYNTHETIC_API_KEY", "api.synthetic.new"),
    "together": ("TOGETHER_API_KEY", "api.together.xyz"),
    "venice": ("VENICE_API_KEY", "api.venice.ai"),
    "vercel": ("AI_GATEWAY_API_KEY", "ai-gateway.vercel.sh"),
    "xai": ("XAI_API_KEY", "api.x.ai"),
    "xiaomi": ("XIAOMI_API_KEY", "api.xiaomimimo.com"),
    "zai": ("ZAI_API_KEY", "api.z.ai"),
}

PROVIDER_ALIASES = {
    "fireworks_ai": "fireworks",
    "together_ai": "together",
    "hf": "huggingface",
    "dashscope": "alibaba",
    "gemini": "google",
    "zhipu": "zai",
}


def _strip_routing_prefix(model: str) -> str:
    """Strip LiteLLM/Harbor routing prefixes like `openai/` when targeting a custom base_url."""
    if model.startswith("openai/"):
        return model[len("openai/"):]
    if model.startswith("anthropic/"):
        return model[len("anthropic/"):]
    return model


def _detect_proxy_base_url(
    base_url: str | None = None,
    env: dict[str, str] | None = None,
) -> tuple[str | None, str, str]:
    """Return `(base_url, api_protocol, default_key_env)` when routing through a proxy/gateway."""
    source = env if env is not None else os.environ
    if base_url:
        return base_url.strip(), "openai-chat", "OPENAI_API_KEY"
    for var, api, key_var in (
        ("QUACK_EVAL_BASE_URL", "openai-chat", "OPENAI_API_KEY"),
        ("OPENAI_BASE_URL", "openai-chat", "OPENAI_API_KEY"),
        ("OPENAI_API_BASE", "openai-chat", "OPENAI_API_KEY"),
        ("ANTHROPIC_BASE_URL", "anthropic-messages", "ANTHROPIC_API_KEY"),
    ):
        val = (source.get(var) or "").strip()
        if val:
            return val, api, key_var
    return None, "openai-chat", "OPENAI_API_KEY"


def quack_model(name: str | None, *, base_url: str | None = None) -> str:
    """Map a Harbor/LiteLLM model string to `<provider>/<model>` for quack."""
    if base_url:
        raw = (name or "").strip()
        if not raw:
            raise ValueError("Model name is required when routing through a custom base_url")
        return f"{PROXY_PROVIDER_ID}/{_strip_routing_prefix(raw)}"
    m = name or "fireworks/accounts/fireworks/models/kimi-k3"
    if m.startswith("openai/"):
        rest = m[len("openai/"):]
        # LiteLLM commonly wraps OpenAI-compatible provider routes as `openai/<provider>/<model>`.
        first = rest.split("/", 1)[0]
        if "/" in rest and PROVIDER_ALIASES.get(first, first) in PROVIDERS:
            m = rest
        else:
            return f"openai/{rest}"
    if "/" not in m:
        m = f"fireworks/accounts/fireworks/models/{m}"
    prefix, rest = m.split("/", 1)
    prefix = PROVIDER_ALIASES.get(prefix, prefix)
    if prefix not in PROVIDERS:
        raise ValueError(
            f"Unsupported benchmark provider {prefix!r} · pass base_url / OPENAI_BASE_URL "
            "or use a configured quack provider"
        )
    return f"{prefix}/{rest}"


def api_key(name: str) -> str:
    key = os.environ.get(name) or ""
    if not key and os.path.exists("/etc/environment"):
        try:
            with open("/etc/environment") as ef:
                for line in ef:
                    if line.startswith(name + "="):
                        key = line.split("=", 1)[1].strip().strip('"').strip("'")
                        break
        except OSError:
            pass
    return key


def render_proxy_provider_toml(
    base_url: str,
    model_id: str,
    *,
    api: str = "openai-chat",
    api_key_env: str | None = "OPENAI_API_KEY",
    context_window: int | None = None,
    reasoning_effort: str | None = None,
) -> str:
    """Build a minimal `providers.d/harbor.toml` pointing quack at a metering proxy or gateway."""
    lines = [
        f"api = {json.dumps(api)}",
        f"base_url = {json.dumps(base_url.rstrip('/'))}",
    ]
    if api_key_env:
        lines.append(f"api_key = {{ env = {json.dumps(api_key_env)} }}")
    entry_parts = [f"id = {json.dumps(model_id)}"]
    if context_window is not None and context_window > 0:
        entry_parts.append(f"context_window = {int(context_window)}")
    if reasoning_effort:
        entry_parts.append(f"reasoning = {{ effort = {json.dumps(reasoning_effort)} }}")
    lines.append(f"models = [{{ {', '.join(entry_parts)} }}]")
    return "\n".join(lines) + "\n"


def render_install_script(version: str | None = None) -> str:
    """Render `install-quack.sh.j2` for a pinned release tag (or latest if omitted)."""
    text = INSTALL_TEMPLATE.read_text()
    ver = (version or "").strip()
    return text.replace("{{ version | default('') }}", ver)


async def install_quack(environment, *, version: str | None = None) -> None:
    """Install quack in the container: upload host binary if present, else fetch release tarball."""
    if os.path.isfile(BIN) and os.path.isdir(DEFAULTS) and not version:
        await environment.exec(f"mkdir -p /usr/local/bin {DEFAULTS}", user="root")
        await environment.upload_file(BIN, BIN)
        await environment.upload_dir(DEFAULTS, DEFAULTS)
        await environment.exec(f"chmod +x {BIN}", user="root")
    else:
        script = render_install_script(version)
        with tempfile.NamedTemporaryFile("w", suffix=".sh", delete=False) as f:
            f.write(script)
            tmp_local = f.name
        try:
            await environment.upload_file(tmp_local, "/tmp/install-quack.sh")
        finally:
            os.unlink(tmp_local)
        res = await environment.exec("bash /tmp/install-quack.sh", user="root")
        if res.return_code != 0:
            raise RuntimeError(
                f"quack release install failed (exit {res.return_code}): "
                f"{(res.stdout or '').strip()} {(res.stderr or '').strip()}"
            )
    res = await environment.exec(f"{BIN} --version")
    if res.return_code != 0:
        raise RuntimeError(
            f"quack does not run in the task container (exit {res.return_code}): "
            f"{(res.stdout or '').strip()} {(res.stderr or '').strip()} "
            "· build a static binary with scripts/install.sh --target x86_64-unknown-linux-musl"
        )


async def ensure_quack(environment, *, version: str | None = None) -> None:
    res = await environment.exec(f"{BIN} --version")
    if res.return_code != 0:
        await install_quack(environment, version=version)


async def upload_prompt(environment, instruction: str) -> None:
    with tempfile.NamedTemporaryFile("w", delete=False) as f:
        f.write(instruction)
        tmp_local = f.name
    try:
        await environment.upload_file(tmp_local, PROMPT)
    finally:
        os.unlink(tmp_local)


async def upload_proxy_provider(
    environment,
    base_url: str,
    model_id: str,
    *,
    api: str = "openai-chat",
    api_key_env: str | None = "OPENAI_API_KEY",
    context_window: int | None = None,
    reasoning_effort: str | None = None,
) -> None:
    """Write `<QUACK_CONFIG_DIR>/providers.d/harbor.toml` inside the task container."""
    providers_dir = AGENT_LOGS / "quack-config" / "providers.d"
    toml_text = render_proxy_provider_toml(
        base_url,
        model_id,
        api=api,
        api_key_env=api_key_env,
        context_window=context_window,
        reasoning_effort=reasoning_effort,
    )
    with tempfile.NamedTemporaryFile("w", suffix=".toml", delete=False) as handle:
        handle.write(toml_text)
        local = handle.name
    try:
        await environment.exec(f"mkdir -p {providers_dir.as_posix()}")
        await environment.upload_file(local, (providers_dir / f"{PROXY_PROVIDER_ID}.toml").as_posix())
    finally:
        os.unlink(local)


async def upload_manifest(environment, model: str, command: str) -> None:
    manifest_path = Path(DEFAULTS).parent / "eval-manifest.json"
    if manifest_path.is_file():
        manifest = json.loads(manifest_path.read_text())
    else:
        manifest = {"version": installed_version()}
    manifest["model"] = model
    manifest["command"] = command
    with tempfile.NamedTemporaryFile("w", delete=False) as handle:
        json.dump(manifest, handle, indent=2)
        local = handle.name
    try:
        await environment.exec(f"mkdir -p {AGENT_LOGS}")
        await environment.upload_file(local, (AGENT_LOGS / "eval-manifest.json").as_posix())
    finally:
        os.unlink(local)


def quack_env(
    model: str | None,
    extra: dict[str, str] | None = None,
    *,
    base_url: str | None = None,
    api_key_env: str | None = None,
) -> dict[str, str]:
    env = dict(extra or {})
    proxy_url, _, default_key_var = _detect_proxy_base_url(base_url, env or None)
    if proxy_url:
        key_name = api_key_env or default_key_var
        key = env.get(key_name) or api_key(key_name)
        if key:
            env[key_name] = key
    else:
        provider = quack_model(model).split("/", 1)[0]
        key_name, _ = PROVIDERS[provider]
        key = env.get(key_name) or api_key(key_name)
        if key:
            env[key_name] = key
        else:
            raise RuntimeError(f"Missing {key_name} · configure the benchmark provider secret")
    env["QUACK_DEFAULTS_DIR"] = DEFAULTS
    env["QUACK_DATA_DIR"] = (AGENT_LOGS / "quack-data").as_posix()
    env["QUACK_CONFIG_DIR"] = (AGENT_LOGS / "quack-config").as_posix()
    env["QUACK_CACHE_DIR"] = (AGENT_LOGS / "quack-cache").as_posix()
    return env


def quack_command(
    model: str | None,
    *,
    base_url: str | None = None,
    profile: str | None = None,
    edit_format: str | None = None,
    reasoning_effort: str | None = None,
    context_window: int | None = None,
    max_steps: int | None = None,
    shell_timeout: int | None = None,
    atif_path: str | None = None,
) -> str:
    # Preserve and retain quack's exit status through tee for infrastructure diagnosis.
    log = (AGENT_LOGS / "quack.log").as_posix()
    steps = max_steps if max_steps is not None else int(os.environ.get("QUACK_EVAL_MAX_STEPS", "500"))
    if steps <= 0:
        raise ValueError("QUACK_EVAL_MAX_STEPS must be positive")
    timeout = (
        shell_timeout
        if shell_timeout is not None
        else int(os.environ.get("QUACK_EVAL_SHELL_TIMEOUT", "300"))
    )
    if timeout <= 0:
        raise ValueError("QUACK_EVAL_SHELL_TIMEOUT must be positive")

    resolved_profile = (
        profile if profile is not None else os.environ.get("QUACK_EVAL_PROFILE", "auto")
    ).strip()
    resolved_edit = (
        edit_format if edit_format is not None else os.environ.get("QUACK_EVAL_EDIT_FORMAT", "auto")
    ).strip()
    resolved_effort = (
        reasoning_effort
        if reasoning_effort is not None
        else os.environ.get("QUACK_EVAL_REASONING_EFFORT", "")
    ).strip()
    resolved_window = context_window
    if resolved_window is None and os.environ.get("QUACK_EVAL_CONTEXT_WINDOW"):
        resolved_window = int(os.environ["QUACK_EVAL_CONTEXT_WINDOW"])
    resolved_atif = atif_path if atif_path is not None else (AGENT_LOGS / "trajectory.json").as_posix()

    argv = [
        BIN,
        "--yolo",
        "--mode", "edit",
        "-c", "sandbox.mode=off",
        "-c", "network.secret_guard=off",
        "-c", "sessions.checkpoints=false",
        "-c", "tools.keep_background_on_exit=true",
        "-c", f"tools.default_timeout_secs={timeout}",
        "-c", f"agent.max_steps={steps}",
        "-c", 'model.small=""',
    ]
    if resolved_profile and resolved_profile != "auto":
        argv += ["--profile", resolved_profile]
    if resolved_edit and resolved_edit != "auto":
        argv += ["-c", f"tools.edit_format={resolved_edit}"]
    if resolved_effort:
        argv += ["--reasoning-effort", resolved_effort]
    if resolved_window is not None and resolved_window > 0:
        argv += ["-c", f"context.window={resolved_window}"]
    argv += ["-m", quack_model(model, base_url=base_url), "exec"]
    if resolved_atif:
        argv += ["--atif", resolved_atif]
    argv.append("-")

    args = shlex.join(argv)
    return (
        f"set -o pipefail; mkdir -p {AGENT_LOGS}; "
        f"cat {PROMPT} | {args} 2>&1 | tee {log}; "
        f'quack_status=$?; echo "quack exit code: $quack_status" >> {log}; exit "$quack_status"'
    )


def installed_version() -> str:
    manifest = Path(DEFAULTS).parent / "eval-manifest.json"
    if manifest.is_file():
        return json.loads(manifest.read_text())["version"]
    return "latest"


def fill_context(context, logs_dir: Path) -> None:
    usage = session_usage(logs_dir)
    if usage is None:
        return
    fields = getattr(type(context), "model_fields", {})
    for name, value in usage.items():
        if name in fields:
            setattr(context, name, value)


def ensure_atif_trajectory(logs_dir: Path) -> Path | None:
    """Keep native trajectory.json if written by quack exec, else synthesize fallback from logs."""
    target = Path(logs_dir) / "trajectory.json"
    if target.is_file() and target.stat().st_size > 0:
        return target
    return export_atif_from_logs(logs_dir, target)


def _extract_model_connection(agent) -> tuple[str | None, str, str | None]:
    """Read optional Harbor ModelConnection attributes if present on the agent instance."""
    conn = getattr(agent, "model_connection", None)
    if conn is None:
        return None, "openai-chat", None
    base_url = getattr(conn, "base_url", None) or getattr(conn, "api_base", None)
    api_format = str(getattr(conn, "api_format", "") or "").lower()
    api = "anthropic-messages" if "anthropic" in api_format else (
        "openai-responses" if "responses" in api_format else "openai-chat"
    )
    key_env = getattr(conn, "api_key_env", None)
    return (str(base_url).strip() if base_url else None), api, key_env


# --- Harbor Adapter ---
try:
    from harbor.agents.installed.base import BaseInstalledAgent as HarborBaseInstalledAgent
    from harbor.environments.base import BaseEnvironment as HarborBaseEnvironment
    from harbor.models.agent.context import AgentContext as HarborAgentContext
    from harbor.agents.model_connection import ModelConnectionSpec as HarborModelConnectionSpec

    try:
        from harbor.agents.capabilities import AgentCapabilities as HarborAgentCapabilities
    except ImportError:
        HarborAgentCapabilities = None

    class QuackHarborAgent(HarborBaseInstalledAgent):
        MODEL_CONNECTION = HarborModelConnectionSpec(passthrough=True)
        if HarborAgentCapabilities is not None:
            capabilities = HarborAgentCapabilities(base_url=True)

        def __init__(
            self,
            *args,
            profile: str | None = None,
            edit_format: str | None = None,
            reasoning_effort: str | None = None,
            base_url: str | None = None,
            api: str | None = None,
            context_window: int | None = None,
            max_steps: int | None = None,
            shell_timeout: int | None = None,
            **kwargs,
        ) -> None:
            super().__init__(*args, **kwargs)
            self._profile = profile
            self._edit_format = edit_format
            self._reasoning_effort = reasoning_effort
            self._base_url = base_url
            self._api = api
            self._context_window = context_window
            self._max_steps = max_steps
            self._shell_timeout = shell_timeout

        @staticmethod
        def name() -> str:
            return "quack"

        def version(self) -> str | None:
            pinned = getattr(self, "_version", None)
            return pinned or installed_version()

        @property
        def _install_agent_template_path(self) -> Path:
            return INSTALL_TEMPLATE

        async def install(self, environment: HarborBaseEnvironment) -> None:
            await install_quack(environment, version=getattr(self, "_version", None))

        def populate_context_post_run(self, context: HarborAgentContext) -> None:
            ensure_atif_trajectory(self.logs_dir)
            fill_context(context, self.logs_dir)

        async def run(
            self,
            instruction: str,
            environment: HarborBaseEnvironment,
            context: HarborAgentContext,
        ) -> None:
            await ensure_quack(environment, version=getattr(self, "_version", None))
            await upload_prompt(environment, instruction)

            conn_url, conn_api, conn_key_env = _extract_model_connection(self)
            proxy_url, detected_api, default_key_var = _detect_proxy_base_url(
                self._base_url or conn_url
            )
            api = self._api or (conn_api if conn_url else detected_api)
            key_env = conn_key_env or default_key_var
            resolved_model = quack_model(self.model_name, base_url=proxy_url)

            if proxy_url:
                model_id = resolved_model.split("/", 1)[1]
                await upload_proxy_provider(
                    environment,
                    proxy_url,
                    model_id,
                    api=api,
                    api_key_env=key_env if (os.environ.get(key_env) or api_key(key_env)) else None,
                    context_window=self._context_window,
                    reasoning_effort=self._reasoning_effort,
                )

            cmd = quack_command(
                self.model_name,
                base_url=proxy_url,
                profile=self._profile,
                edit_format=self._edit_format,
                reasoning_effort=self._reasoning_effort,
                context_window=self._context_window,
                max_steps=self._max_steps,
                shell_timeout=self._shell_timeout,
            )
            await upload_manifest(environment, resolved_model, cmd)
            env = quack_env(self.model_name, base_url=proxy_url, api_key_env=key_env)
            await environment.exec(cmd, env=env)
except ImportError:
    pass

# --- Pier Adapter ---
try:
    from pier.agents.installed.base import BaseInstalledAgent as PierBaseInstalledAgent
    from pier.environments.base import BaseEnvironment as PierBaseEnvironment
    from pier.models.agent.context import AgentContext as PierAgentContext
    from pier.models.agent.install import AgentInstallSpec, InstallStep
    from pier.models.agent.network import NetworkAllowlist

    class QuackPierAgent(PierBaseInstalledAgent):
        @staticmethod
        def name() -> str:
            return "quack"

        def version(self) -> str | None:
            return installed_version()

        def network_allowlist(self) -> NetworkAllowlist:
            proxy_url, _, _ = _detect_proxy_base_url()
            if proxy_url:
                host = urlparse(proxy_url).hostname
                return NetworkAllowlist(domains=[host] if host else [])
            model = quack_model(self.model_name)
            return NetworkAllowlist(domains=[PROVIDERS[model.split("/", 1)[0]][1]])

        def install_spec(self) -> AgentInstallSpec:
            # Baked into the agent image, where the binary isn't there yet; setup()
            # uploads and checks it.
            return AgentInstallSpec(
                agent_name=self.name(),
                version=self.version(),
                steps=[InstallStep(user="root", run="true")],
            )

        def populate_context_post_run(self, context: PierAgentContext) -> None:
            ensure_atif_trajectory(self.logs_dir)
            fill_context(context, self.logs_dir)

        async def setup(self, environment: PierBaseEnvironment) -> None:
            await install_quack(environment)

        async def install(self, environment: PierBaseEnvironment) -> None:
            await install_quack(environment)

        async def run(
            self,
            instruction: str,
            environment: PierBaseEnvironment,
            context: PierAgentContext,
        ) -> None:
            await ensure_quack(environment)
            await upload_prompt(environment, instruction)

            env = environment.agent_process_env({}) or {}
            proxy_url, api, default_key_var = _detect_proxy_base_url(env=env)
            resolved_model = quack_model(self.model_name, base_url=proxy_url)
            if proxy_url:
                model_id = resolved_model.split("/", 1)[1]
                await upload_proxy_provider(
                    environment,
                    proxy_url,
                    model_id,
                    api=api,
                    api_key_env=default_key_var if (env.get(default_key_var) or api_key(default_key_var)) else None,
                )

            cmd = quack_command(self.model_name, base_url=proxy_url)
            await upload_manifest(environment, resolved_model, cmd)
            env = quack_env(self.model_name, env, base_url=proxy_url, api_key_env=default_key_var)

            # Upload CA certificate if present in the runtime environment
            for ca_cand in [
                "/usr/local/share/ca-certificates/runta-egress.crt",
                "/etc/ssl/certs/ca-certificates.crt",
            ]:
                if os.path.exists(ca_cand):
                    try:
                        await environment.upload_file(ca_cand, "/tmp/runta-ca.crt")
                        env["SSL_CERT_FILE"] = "/tmp/runta-ca.crt"
                        env["REQUESTS_CA_BUNDLE"] = "/tmp/runta-ca.crt"
                        break
                    except Exception:
                        pass

            await environment.exec(cmd, env=env)
except ImportError:
    pass


def register():
    """Register quack in Harbor and Pier agent factories and enums."""
    try:
        from harbor.models.agent.name import AgentName as HAgentName
        from harbor.agents.factory import AgentFactory as HAgentFactory
        if "quack" not in HAgentName.values():
            m = str.__new__(HAgentName, "quack")
            m._name_ = "QUACK"
            m._value_ = "quack"
            HAgentName._member_map_["QUACK"] = m
            HAgentName._value2member_map_["quack"] = m
            if hasattr(HAgentName, "_member_names_"):
                HAgentName._member_names_.append("QUACK")
            type.__setattr__(HAgentName, "QUACK", m)
        m = HAgentName("quack")
        HAgentFactory._AGENT_MAP[m] = "quack_adapter:QuackHarborAgent"
    except Exception:
        pass

    try:
        from pier.models.agent.name import AgentName as PAgentName
        from pier.agents.factory import AgentFactory as PAgentFactory
        if "quack" not in PAgentName.values():
            m = str.__new__(PAgentName, "quack")
            m._name_ = "QUACK"
            m._value_ = "quack"
            PAgentName._member_map_["QUACK"] = m
            PAgentName._value2member_map_["quack"] = m
            if hasattr(PAgentName, "_member_names_"):
                PAgentName._member_names_.append("QUACK")
            type.__setattr__(PAgentName, "QUACK", m)
        m = PAgentName("quack")
        if "QuackPierAgent" in globals():
            PAgentFactory._AGENT_MAP[m] = QuackPierAgent
    except Exception:
        pass


register()
