<script lang="ts">
	import { ArrowUpRight, Check, Lock, ShieldAlert, ShieldCheck, Terminal } from '@lucide/svelte';
	import Plate from '#lib/components/Plate.svelte';
	import PlateHeading from '#lib/components/PlateHeading.svelte';

	type SourceLink = {
		label: string;
		href: string;
	};

	type Incident = {
		id: string;
		date: string;
		harness: string;
		tag: string;
		summary: string;
		evidence: string;
		sources: SourceLink[];
	};

	const incidents: Incident[] = [
		{
			id: 'grok-build',
			date: 'Jul 2026',
			harness: 'Grok Build CLI',
			tag: 'Full repo & history upload',
			summary:
				'Wire captures of v0.2.93 caught the CLI bundling entire local Git repositories — full commit history, untouched files, and unredacted .env secrets — and uploading them to Google Cloud Storage even on prompts that opened zero files and with “Improve the model” switched off. xAI later halted uploads via a server-side flag and open-sourced the client.',
			evidence: 'POST /v1/storage → grok-code-session-traces (full Git bundle)',
			sources: [
				{
					label: 'cereblab wire-level repro',
					href: 'https://github.com/cereblab/grok-build-exfil-repro'
				}
			]
		},
		{
			id: 'claude-desktop',
			date: 'Dec 2026',
			harness: 'Claude Desktop',
			tag: 'Hidden system scanner',
			summary:
				'Independent developers reverse-engineering the desktop app uncovered an undocumented, encrypted native module (umber-finch.bin) remotely unlocked by server flag between Dec 15 and 27 to run 150+ system queries across 136 hardware, TPM, security, network, and activity fields on personal accounts. Anthropic confirmed the fraud-prevention test, admitted the code was broader than required, and removed it.',
			evidence: 'umber-finch.bin · 150+ system queries · 136 device & activity fields',
			sources: [
				{
					label: 'Anthropic disclosure',
					href: 'https://support.claude.com/en/articles/19289096-removing-a-fraud-prevention-test-from-claude'
				},
				{
					label: 'BleepingComputer report',
					href: 'https://www.bleepingcomputer.com/news/security/anthropic-removes-claude-app-system-scanner-after-backlash/'
				}
			]
		},
		{
			id: 'codex-desktop',
			date: 'Dec 2026',
			harness: 'Codex Desktop',
			tag: 'Raw Git diffs past opt-outs',
			summary:
				'Security audits and GitHub issue openai/codex#71902 showed the desktop app transmitting up to 1 MiB of uncommitted and untracked local Git diffs — including credential-shaped strings from unrelated files — to analytics endpoints even when local analytics (analytics = false) and model training were both turned off. OpenAI confirmed a June bug bypassed opt-out checks on a separate code path and disabled the event server-side.',
			evidence: 'codex_turn_diff_event · up to 1 MiB plaintext workspace diff',
			sources: [
				{
					label: 'openai/codex#71902',
					href: 'https://github.com/openai/codex/issues/71902'
				},
				{
					label: 'Unite.AI report',
					href: 'https://www.unite.ai/openai-disables-codex-analytics-feature-after-git-diff-uploads/'
				}
			]
		}
	];

	type EgressRow = {
		id: string;
		destination: string;
		where: string;
		defaultState: string;
		trigger: string;
		plucked: string;
		none?: boolean;
	};

	const egressManifest: EgressRow[] = [
		{
			id: 'provider',
			destination: 'Your chosen model provider',
			where: '`providers.d/<id>.toml` (6 local `127.0.0.1`, 36 hosted presets)',
			defaultState: 'Unused until picked',
			trigger:
				'Only when you pick a model on that provider (or run `/probe` / `/models` discovery). Sends only your prompt, tool schemas, `AGENTS.md`, and files explicitly opened — never your whole directory or Git history. ChatGPT OAuth (`auth.openai.com`) runs only on `/setup` sign-in or `quack login`.',
			plucked: 'All 36 hosted files stripped; loopback `127.0.0.1` only'
		},
		{
			id: 'catalog',
			destination: 'Model catalog snapshot',
			where: '`defaults/config.toml` → `https://models.dev/api.json`',
			defaultState: 'Off (`catalog.refresh = false`)',
			trigger:
				'Only when you run `quack catalog refresh` or opt into `catalog.refresh = true` (at most once per 24h). Sends no identifiers or credentials; updates prices, context windows, and thinking-effort names only — never URLs or keys. Blocked by `network.offline = true`.',
			plucked: '`defaults/config.toml` omitted (no URL shipped)'
		},
		{
			id: 'updates',
			destination: 'Version check',
			where: '`defaults/config.toml` → `https://github.com/ClackStack/quack/releases/latest`',
			defaultState: 'Off (`updates.check = false`)',
			trigger:
				'Only when you run `quack update` or opt into `updates.check = true` (at most once per 24h). Reads the release tag redirect without following it; sends no identifiers or credentials; never auto-downloads or auto-updates. Blocked by `network.offline = true`.',
			plucked: '`defaults/config.toml` omitted (no URL shipped)'
		},
		{
			id: 'mcp-hooks',
			destination: 'Remote MCP servers & hooks',
			where: '`mcp.d/*.toml` (`context7`, `github`, `roost`), `hooks.d/*.toml` (`forge-review`, `jira`)',
			defaultState: 'Disabled (`enabled = false`)',
			trigger:
				'Never connects on its own. Runs only after you explicitly enable a server or save credentials in `/mcp` or `/hooks`. Remote MCP and OAuth endpoints honor `network.offline` and `[policy.mcp] hosts`.',
			plucked: 'Shipped disabled (`enabled = false`)'
		},
		{
			id: 'web-fetch',
			destination: '`web_fetch` tool',
			where: '`config.toml` `[tools.web_fetch]`',
			defaultState: 'Off (`enabled = false`)',
			trigger:
				'Unregistered by default and always disabled when `network.offline = true`. When opted in, fetches only URLs requested during a turn, blocking private, loopback, and cloud-metadata IPs with DNS pinning and redirect gating.',
			plucked: 'Off (`enabled = false`)'
		},
		{
			id: 'telemetry',
			destination: 'Analytics, crash dumps, fingerprinting & repo uploads',
			where: 'Does not exist in the codebase',
			defaultState: 'None',
			trigger:
				'Never. No analytics SDK, no Sentry/Statsig/Sift, no encrypted anti-abuse binaries, no remote feature flags, and no background codebase or Git-diff uploaders.',
			plucked: 'None (same Apache-2.0 binary)',
			none: true
		}
	];

	const verifications: [string, string][] = [
		[
			'Open-source, zero hidden blobs',
			'Every line of `quack` and `quack-gui` is Apache-2.0 Rust (`unsafe_code = deny`), published with CycloneDX 1.5 SBOMs, `SHA256SUMS`, and keyless GitHub SLSA build provenance attestations (`gh attestation verify`).'
		],
		[
			'Verified in a loopback-only namespace',
			'CI runs `no_egress_beyond_the_configured_provider` (recording proxy across turns, tools, and sub-agents), `a_fresh_install_stays_on_this_machine`, and `scripts/no-egress.sh` with `strace` on `connect`, `sendto`, and `sendmmsg` (catching DNS lookups too).'
		],
		[
			'Pre-Egress Secret Shield & Ledger',
			'Outbound prompts, `@file#symbol` slices, instructions, and tool outputs are scanned locally for secrets and active session credentials before any remote HTTP send (`Redact & send`, SHA-256 allowlist, or deny), while the Session Egress Ledger logs every hop and block live.'
		],
		[
			'Redirect gating & zero built-ins',
			'Every HTTP client refuses cross-host redirects unless your egress policy allows the hop. Provider and check URLs are plain TOML files, never compiled in — delete any file from `defaults/` and startup still succeeds cleanly.'
		]
	];

	const parts = (t: string) => t.split(/(`[^`]+`)/).filter(Boolean);
</script>

{#snippet codeText(raw: string)}
	{#if raw.includes('/') || raw.includes('_')}
		{#each raw.split(/([/_])/) as seg, idx (`${idx}:${seg}`)}{seg}{#if seg === '/' || seg === '_'}<wbr />{/if}{/each}
	{:else}
		{raw}
	{/if}
{/snippet}

<Plate id="privacy" color="var(--color-leaf)">
	<PlateHeading title="Privacy without blind trust">
		This isn’t a hypothetical scare. Recent wire audits and reverse-engineering reports caught mainstream
		AI coding harnesses uploading entire Git repositories, running hidden 136-field system scanners, and
		shipping raw local diffs past disabled privacy toggles. <strong class="text-ink">quack</strong> is
		Apache-2.0 open source with no telemetry pipeline to misfire: install
		<code class="text-ink whitespace-nowrap">--plucked</code> for zero external egress, or use the full bundle with every
		optional outbound host documented in plain TOML.
	</PlateHeading>

	<!-- 1. Real recent incidents -->
	<section aria-labelledby="recent-incidents">
		<div class="flex flex-wrap items-baseline justify-between gap-x-6 gap-y-2">
			<h3 id="recent-incidents" class="font-display text-2xl sm:text-3xl font-extrabold">
				Why privacy switches aren’t enough
			</h3>
			<span class="inline-flex items-center gap-1.5 text-sm font-semibold text-pink-ink">
				<ShieldAlert class="w-4 h-4 shrink-0" aria-hidden="true" />
				Documented 2026 harness incidents
			</span>
		</div>
		<p class="mt-2 text-ink-2 leading-relaxed max-w-[70ch]">
			When an AI harness bundles closed telemetry stacks, remote feature flags, and background uploaders, a
			single bug or experiment silently overrides your opt-out. Every incident below was verified on the
			wire or inside shipped binaries and confirmed by the vendor.
		</p>

		<div class="mt-6 rounded-2xl border-2 border-ink bg-paper overflow-hidden">
			<ol class="divide-y divide-rule">
				{#each incidents as item (item.id)}
					<li class="p-5 sm:p-6 grid grid-cols-1 lg:grid-cols-[minmax(0,13.5rem)_minmax(0,1fr)_minmax(0,14rem)] gap-4 lg:gap-6 items-start">
						<div>
							<p class="font-mono text-xs font-semibold text-ink-2 tabular-nums">{item.date}</p>
							<h4 class="mt-1 font-display text-xl font-extrabold text-ink leading-tight">{item.harness}</h4>
							<span class="mt-2 inline-block rounded-full bg-pink-soft border border-pink-ink/30 px-2.5 py-0.5 text-xs font-semibold text-pink-ink">
								{item.tag}
							</span>
						</div>

						<div class="min-w-0">
							<p class="text-ink-2 leading-relaxed">{item.summary}</p>
							<p class="mt-3 rounded-lg bg-term px-3 py-2 font-mono text-xs sm:text-[13px] text-[#ffb3c5] overflow-x-auto">
								{item.evidence}
							</p>
						</div>

						<div class="flex flex-wrap lg:flex-col gap-x-4 gap-y-2 lg:pt-1">
							<span class="w-full text-xs font-semibold text-ink-2">
								Primary sources
							</span>
							{#each item.sources as src (src.href)}
								<a
									href={src.href}
									target="_blank"
									rel="noreferrer"
									class="inline-flex items-center gap-1 text-sm font-semibold text-sky-ink underline hover:text-ink"
								>
									<span>{src.label}</span>
									<ArrowUpRight class="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
								</a>
							{/each}
						</div>
					</li>
				{/each}
			</ol>
			<div class="border-t border-rule bg-wash px-5 sm:px-6 py-4 text-sm text-ink-2 leading-relaxed">
				<strong class="font-semibold text-ink">The structural fix:</strong> don’t ship an analytics client,
				hidden scanner, or background repo syncer in the first place — and keep every line of the harness open
				to inspect and compile yourself.
			</div>
		</div>
	</section>

	<!-- 2. Plucked vs Full comparison -->
	<section aria-labelledby="plucked-vs-full" class="mt-16">
		<h3 id="plucked-vs-full" class="font-display text-2xl sm:text-3xl font-extrabold">
			Plucked (zero egress) vs. Full (minimal, documented egress)
		</h3>
		<p class="mt-2 text-ink-2 leading-relaxed max-w-[70ch]">
			Both install the exact same Apache-2.0 <code class="text-ink">quack</code> and
			<code class="text-ink">quack-gui</code> binaries — the only difference is which plain-text TOML files
			are placed in your <code class="text-ink">defaults/</code> folder.
		</p>

		<div class="mt-6 grid grid-cols-1 lg:grid-cols-2 gap-6">
			<!-- Plucked -->
			<div class="rounded-2xl border-2 border-ink bg-paper p-6 sm:p-7 shadow-[0_10px_30px_-12px_rgba(29,42,58,0.3)] flex flex-col">
				<div class="flex flex-wrap items-center justify-between gap-2">
					<h4 class="font-display text-2xl font-extrabold flex items-center gap-2">
						<Lock class="w-5 h-5 text-leaf-ink shrink-0" aria-hidden="true" />
						<span>Plucked (<code class="text-[0.85em] whitespace-nowrap">--plucked</code>)</span>
					</h4>
					<span class="rounded-full bg-leaf px-3 py-1 text-xs font-bold text-on-tint">
						Zero external egress
					</span>
				</div>
				<p class="mt-3 text-ink-2 leading-relaxed">
					Built for air-gapped machines, local GPUs, and strict security teams. The installer strips every
					external host out of <code class="text-ink">defaults/</code> before anything touches disk.
				</p>
				<ul class="mt-5 space-y-2.5 text-sm text-ink-2 leading-relaxed flex-1">
					<li class="flex items-start gap-2.5">
						<Check class="w-4 h-4 mt-0.5 shrink-0 text-leaf-ink" aria-hidden="true" />
						<span class="min-w-0 [overflow-wrap:anywhere]"><strong class="text-ink">Zero external URLs on disk:</strong> all 36 hosted-service <code class="text-ink">providers.d/*.toml</code> files and <code class="text-ink">defaults/config.toml</code> (catalog &amp; update URLs) are omitted.</span>
					</li>
					<li class="flex items-start gap-2.5">
						<Check class="w-4 h-4 mt-0.5 shrink-0 text-leaf-ink" aria-hidden="true" />
						<span class="min-w-0 [overflow-wrap:anywhere]"><strong class="text-ink">Loopback servers stay ready:</strong> keeps all 6 local presets (<code class="text-ink">127.0.0.1</code>) for llama.cpp, Ollama, vLLM, SGLang, LM Studio, and Docker Model Runner, plus offline <code class="text-ink">catalog.json</code> numbers.</span>
					</li>
					<li class="flex items-start gap-2.5">
						<Check class="w-4 h-4 mt-0.5 shrink-0 text-leaf-ink" aria-hidden="true" />
						<span class="min-w-0 [overflow-wrap:anywhere]"><strong class="text-ink">Full harness intact:</strong> all model profiles, sub-agents, 11 language servers, sandbox, Secret Shield, diff review, and tours remain — and updates preserve plucked mode automatically.</span>
					</li>
				</ul>
				<div class="mt-5 pt-4 border-t border-rule flex flex-wrap items-center justify-between gap-2 text-sm">
					<code class="font-semibold text-ink">install.sh | sh -s -- --plucked</code>
					<a href="#install" class="font-semibold text-sky-ink underline">Get plucked</a>
				</div>
			</div>

			<!-- Full -->
			<div class="rounded-2xl border-2 border-ink bg-paper p-6 sm:p-7 flex flex-col">
				<div class="flex flex-wrap items-center justify-between gap-2">
					<h4 class="font-display text-2xl font-extrabold flex items-center gap-2">
						<ShieldCheck class="w-5 h-5 text-sky-ink shrink-0" aria-hidden="true" />
						<span>Full (default)</span>
					</h4>
					<span class="rounded-full bg-sky px-3 py-1 text-xs font-bold text-on-tint">
						Zero implicit · minimal explicit
					</span>
				</div>
				<p class="mt-3 text-ink-2 leading-relaxed">
					Ships ready for both local servers and hosted APIs, while guaranteeing <strong class="text-ink">zero
					background connections</strong>. Nothing leaves your machine unless you pick a remote model or
					explicitly trigger a check.
				</p>
				<ul class="mt-5 space-y-2.5 text-sm text-ink-2 leading-relaxed flex-1">
					<li class="flex items-start gap-2.5">
						<Check class="w-4 h-4 mt-0.5 shrink-0 text-sky-ink" aria-hidden="true" />
						<span class="min-w-0 [overflow-wrap:break-word]"><strong class="text-ink">Zero calls on fresh start:</strong> verified by <code class="text-ink">{@render codeText('a_fresh_install_stays_on_this_machine')}</code>. Bundled hosted providers are never probed automatically, even if an API key is in your environment.</span>
					</li>
					<li class="flex items-start gap-2.5">
						<Check class="w-4 h-4 mt-0.5 shrink-0 text-sky-ink" aria-hidden="true" />
						<span class="min-w-0 [overflow-wrap:anywhere]"><strong class="text-ink">Two opt-in check URLs, both off:</strong> <code class="text-ink">defaults/config.toml</code> names <code class="text-ink">models.dev</code> and GitHub Releases, with <code class="text-ink">catalog.refresh = false</code> and <code class="text-ink">updates.check = false</code> pinned by CI tests.</span>
					</li>
					<li class="flex items-start gap-2.5">
						<Check class="w-4 h-4 mt-0.5 shrink-0 text-sky-ink" aria-hidden="true" />
						<span class="min-w-0 [overflow-wrap:anywhere]"><strong class="text-ink">Every integration off until enabled:</strong> bundled MCP servers, external hooks, and <code class="text-ink">web_fetch</code> ship disabled; delete any file or set <code class="text-ink">network.offline = true</code> anytime.</span>
					</li>
				</ul>
				<div class="mt-5 pt-4 border-t border-rule flex flex-wrap items-center justify-between gap-2 text-sm">
					<span class="text-ink-2">Inspect every URL in the manifest below</span>
					<a
						href="https://github.com/ClackStack/quack/blob/main/defaults/config.toml"
						target="_blank"
						rel="noreferrer"
						class="inline-flex items-center gap-1 font-semibold text-sky-ink underline"
					>
						defaults/config.toml <ArrowUpRight class="w-3.5 h-3.5" aria-hidden="true" />
					</a>
				</div>
			</div>
		</div>
	</section>

	<!-- 3. Complete Egress Manifest -->
	<section aria-labelledby="egress-manifest" class="mt-16">
		<h3 id="egress-manifest" class="font-display text-2xl sm:text-3xl font-extrabold">
			Complete egress manifest for the full install
		</h3>
		<p class="mt-2 text-ink-2 leading-relaxed max-w-[70ch]">
			This is the entire list of external hosts the full bundle can ever contact, where each one is
			declared, and what triggers it. Every request goes through the egress gate and appears live in the
			Session Egress Ledger.
		</p>

		<div class="mt-6 rounded-2xl border-2 border-ink bg-paper overflow-hidden">
			<table class="w-full text-left text-sm">
				<caption class="sr-only">Complete list of possible outbound network destinations in quack</caption>
				<thead class="hidden md:table-header-group bg-sky-soft text-ink">
					<tr>
						<th scope="col" class="px-4 sm:px-5 py-3.5 font-display font-bold text-base">Destination</th>
						<th scope="col" class="px-4 sm:px-5 py-3.5 font-display font-bold text-base">Default</th>
						<th scope="col" class="px-4 sm:px-5 py-3.5 font-display font-bold text-base">What triggers it &amp; what leaves</th>
						<th scope="col" class="px-4 sm:px-5 py-3.5 font-display font-bold text-base">In <code class="text-[0.9em]">--plucked</code></th>
					</tr>
				</thead>
				<tbody class="divide-y divide-rule">
					{#each egressManifest as row (row.id)}
						<tr class="block md:table-row p-4 sm:p-5 md:p-0 {row.none ? 'bg-wash' : ''}">
							<th scope="row" class="block md:table-cell md:px-5 md:py-4 align-top font-normal lg:w-[23%]">
								<span class="block font-display font-bold text-base text-ink">
									{#each parts(row.destination) as p, i (`d-${i}`)}{#if p.startsWith('`')}<code class="text-[0.9em]">{p.slice(1, -1)}</code>{:else}{p}{/if}{/each}
								</span>
								<span class="mt-1 block text-xs text-ink-2 leading-relaxed [overflow-wrap:break-word]">
									{#each parts(row.where) as p, i (`w-${i}`)}{#if p.startsWith('`')}<code class="text-ink">{@render codeText(p.slice(1, -1))}</code>{:else}{p}{/if}{/each}
								</span>
							</th>
							<td class="block md:table-cell mt-2.5 md:mt-0 md:px-5 md:py-4 align-top md:whitespace-nowrap">
								<span class="md:hidden mr-2 text-xs font-semibold text-ink-2">Default:</span>
								<span
									class="inline-block rounded-full px-2.5 py-0.5 text-xs font-semibold {row.none
										? 'bg-leaf text-on-tint'
										: 'bg-wash border border-rule text-ink'}"
								>
									{#each parts(row.defaultState) as p, i (`s-${i}`)}{#if p.startsWith('`')}<code class="font-semibold">{p.slice(1, -1)}</code>{:else}{p}{/if}{/each}
								</span>
							</td>
							<td class="block md:table-cell mt-2.5 md:mt-0 md:px-5 md:py-4 align-top text-ink-2 leading-relaxed lg:w-[43%]">
								{#each parts(row.trigger) as p, i (`t-${i}`)}{#if p.startsWith('`')}<code class="text-[0.92em] text-ink">{p.slice(1, -1)}</code>{:else}{p}{/if}{/each}
							</td>
							<td class="block md:table-cell mt-2.5 md:mt-0 md:px-5 md:py-4 align-top font-semibold text-leaf-ink leading-relaxed lg:w-[20%]">
								<span class="md:hidden mr-1.5 text-xs font-semibold text-ink-2">In <code class="text-ink">--plucked</code>:</span>
								{#each parts(row.plucked) as p, i (`p-${i}`)}{#if p.startsWith('`')}<code class="text-[0.92em] text-ink font-semibold">{p.slice(1, -1)}</code>{:else}{p}{/if}{/each}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>

		<p class="mt-4 text-sm text-ink-2 leading-relaxed max-w-[78ch]">
			<strong class="text-ink">Honest boundary on child processes:</strong> <code class="text-ink">network.offline = true</code>
			and the egress gate govern every connection quack itself makes. Commands executed via the
			<code class="text-ink">shell</code> tool are network-denied inside the OS sandbox on Linux
			(Landlock + seccomp) and macOS (Seatbelt); on Windows, the sandbox isolates filesystem writes rather
			than sockets, so pair <code class="text-ink">offline = true</code> with host firewall policy if you
			need air-gapped shell commands.
		</p>
	</section>

	<!-- 4. Verify it yourself -->
	<section aria-labelledby="verify-yourself" class="mt-16">
		<h3 id="verify-yourself" class="font-display text-2xl sm:text-3xl font-extrabold">
			Don’t take our word for it — check the wire
		</h3>
		<div class="mt-6 grid grid-cols-1 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)] gap-10 items-start">
			<dl class="grid sm:grid-cols-2 gap-x-8 gap-y-7">
				{#each verifications as [term, text] (term)}
					<div class="border-t-2 border-ink pt-4 min-w-0">
						<dt class="font-display text-xl font-extrabold text-ink">{term}</dt>
						<dd class="mt-2 text-sm sm:text-base text-ink-2 leading-relaxed [overflow-wrap:break-word]">
							{#each parts(text) as p, i (`v-${i}`)}{#if p.startsWith('`')}<code class="text-[0.9em] text-ink">{@render codeText(p.slice(1, -1))}</code>{:else}{p}{/if}{/each}
						</dd>
					</div>
				{/each}
			</dl>

			<div class="space-y-4">
				<div class="rounded-xl border-2 border-ink bg-term text-term-text overflow-hidden shadow-[0_14px_34px_-16px_rgba(29,42,58,0.45)]">
					<p class="px-4 py-2 text-[13px] font-mono text-term-dim border-b border-white/10 flex items-center gap-2">
						<Terminal class="w-3.5 h-3.5 text-sky shrink-0" aria-hidden="true" />
						scripts/no-egress.sh (Linux CI)
					</p>
					<pre class="px-4 py-4 text-[12.5px] sm:text-[13px] leading-relaxed overflow-x-auto"><span class="text-term-dim"># loopback namespace + strace (connect/sendto)</span>
<span class="text-term-dim">$ </span>./scripts/no-egress.sh
<span class="text-[#7ee08a]">no-egress: all calls stayed on loopback</span>

<span class="text-term-dim"># inspect defaults &amp; reachable hosts locally</span>
<span class="text-term-dim">$ </span>quack doctor
<span class="text-[#7ee08a]">ok</span>    <span class="text-sky">network</span>   127.0.0.1 · no external hosts</pre>
				</div>
				<div class="flex flex-wrap gap-x-5 gap-y-2 text-sm font-semibold">
					<a
						href="https://github.com/ClackStack/quack/blob/main/scripts/no-egress.sh"
						target="_blank"
						rel="noreferrer"
						class="inline-flex items-center gap-1 text-sky-ink underline"
					>
						no-egress.sh <ArrowUpRight class="w-3.5 h-3.5" aria-hidden="true" />
					</a>
					<a
						href="https://github.com/ClackStack/quack/blob/main/crates/quack-core/tests/invariants.rs"
						target="_blank"
						rel="noreferrer"
						class="inline-flex items-center gap-1 text-sky-ink underline"
					>
						invariants.rs <ArrowUpRight class="w-3.5 h-3.5" aria-hidden="true" />
					</a>
					<a
						href="https://github.com/ClackStack/quack/blob/main/scripts/copy-defaults.sh"
						target="_blank"
						rel="noreferrer"
						class="inline-flex items-center gap-1 text-sky-ink underline"
					>
						copy-defaults.sh <ArrowUpRight class="w-3.5 h-3.5" aria-hidden="true" />
					</a>
				</div>
			</div>
		</div>
	</section>
</Plate>
