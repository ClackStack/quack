<script lang="ts">
	import iconUrl from '#lib/assets/icon.png';
	import JobsOverview from '#lib/components/JobsOverview.svelte';
	import {
		describeJob,
		projectJobs,
		projectName,
		shortenPath as shorten,
		summarizeJobs,
		type JobActionTarget
	} from '#lib/jobs';
	import type { Session } from '#lib/session.svelte';
	import { samePath, type SidebarProject } from '#lib/workspaces.svelte';

	let {
		session,
		sessions,
		projects,
		opening = false,
		openingCwd = null,
		railTab = $bindable<'projects' | 'jobs'>('projects'),
		onSelectProject,
		onCloseProject,
		onSelectJob,
		onInterruptJob,
		onDismissIssue,
		onReopenJob,
		onCloseJob,
		onNewTab
	}: {
		session: Session;
		sessions: Session[];
		projects: SidebarProject[];
		opening?: boolean;
		openingCwd?: string | null;
		railTab?: 'projects' | 'jobs';
		onSelectProject: (cwd: string) => void;
		onCloseProject: (cwd: string) => void;
		onSelectJob: (tab: number, target?: JobActionTarget) => void;
		onInterruptJob: (tab: number) => void;
		onDismissIssue: (tab: number) => void;
		onReopenJob: (tab: number) => void;
		onCloseJob: (tab: number) => void;
		onNewTab: () => void;
	} = $props();

	let projectsTabBtn: HTMLButtonElement | undefined = $state();
	let jobsTabBtn: HTMLButtonElement | undefined = $state();

	const busy = $derived(session.streaming || session.turnPending);
	const activeSummary = $derived(describeJob(session));
	const jobStatus = $derived(activeSummary.compactStatus);
	const jobs = $derived(projectJobs(session.sessions, session.sessionId, session.title));
	const jobsCounts = $derived(summarizeJobs(sessions));

	const jobsTabAria = $derived.by(() => {
		const parts = [`Jobs, ${jobsCounts.total} active`];
		if (jobsCounts.input > 0) parts.push(`${jobsCounts.input} waiting on you`);
		if (jobsCounts.error > 0) parts.push(`${jobsCounts.error} issue${jobsCounts.error === 1 ? '' : 's'}`);
		if (jobsCounts.working > 0) parts.push(`${jobsCounts.working} working`);
		return parts.join(', ');
	});

	const disabled = $derived(
		session.closed ||
			session.starting ||
			session.switching ||
			session.setupWorking ||
			busy ||
			!!session.trust ||
			!session.currentModel
	);

	function onTabKeyDown(e: KeyboardEvent) {
		if (e.key === 'ArrowRight' || e.key === 'End') {
			e.preventDefault();
			railTab = 'jobs';
			jobsTabBtn?.focus();
		} else if (e.key === 'ArrowLeft' || e.key === 'Home') {
			e.preventDefault();
			railTab = 'projects';
			projectsTabBtn?.focus();
		}
	}
</script>

<aside class="rail cloth" aria-label="Projects and jobs">
	<div class="rail-top">
		<div class="brand" title={`_(•)> quack ${session.info?.version ?? ''}`}>
			<img class="brand-duck" src={iconUrl} alt="" />
			<span class="brand-name">quack</span>
		</div>

		<div class="rail-tabs" role="tablist" aria-label="Sidebar view">
			<span class={['rail-slider', { jobs: railTab === 'jobs' }]} aria-hidden="true"></span>
			<button
				bind:this={projectsTabBtn}
				type="button"
				role="tab"
				id="rail-tab-projects"
				class={['rail-tab', { active: railTab === 'projects' }]}
				aria-selected={railTab === 'projects'}
				aria-controls="rail-panel-projects"
				tabindex={railTab === 'projects' ? 0 : -1}
				onclick={() => (railTab = 'projects')}
				onkeydown={onTabKeyDown}
			>
				<span>Projects</span>
				{#if projects.length > 0}
					<span class="tab-badge">{projects.length}</span>
				{/if}
			</button>
			<button
				bind:this={jobsTabBtn}
				type="button"
				role="tab"
				id="rail-tab-jobs"
				class={['rail-tab', { active: railTab === 'jobs' }]}
				aria-label={jobsTabAria}
				aria-selected={railTab === 'jobs'}
				aria-controls="rail-panel-jobs"
				tabindex={railTab === 'jobs' ? 0 : -1}
				onclick={() => (railTab = 'jobs')}
				onkeydown={onTabKeyDown}
			>
				{#if jobsCounts.attention > 0 || jobsCounts.working > 0}
					<span
						class={[
							'tab-dot',
							{
								error: jobsCounts.error > 0 && jobsCounts.input === 0,
								working: jobsCounts.attention === 0 && jobsCounts.working > 0
							}
						]}
						aria-hidden="true"
					></span>
				{/if}
				<span>Jobs</span>
				<span
					class={[
						'tab-badge',
						{
							input: jobsCounts.input > 0,
							error: jobsCounts.error > 0 && jobsCounts.input === 0
						}
					]}
				>
					{jobsCounts.attention > 0 ? jobsCounts.attention : jobsCounts.total}
				</span>
			</button>
		</div>
	</div>

	{#if railTab === 'projects'}
		<div
			id="rail-panel-projects"
			role="tabpanel"
			aria-labelledby="rail-tab-projects"
			class="rail-panel"
		>
			<section>
				<h2>Projects</h2>
				<button type="button" class="open" disabled={opening} onclick={onNewTab}>
					<svg viewBox="0 0 24 24" aria-hidden="true"
						><path
							d="M3.5 7.2c0-1 .8-1.7 1.7-1.7h4.2l2 2.2h7.4c1 0 1.7.8 1.7 1.7v8.4c0 1-.8 1.7-1.7 1.7H5.2c-1 0-1.7-.8-1.7-1.7z"
							fill="none"
							stroke="currentColor"
							stroke-width="1.7"
							stroke-linejoin="round"
						/><path
							d="M12.5 11.5v5M10 14h5"
							fill="none"
							stroke="currentColor"
							stroke-width="1.7"
							stroke-linecap="round"
						/></svg
					>
					Open a project…
				</button>
				<ul class="projects">
					{#each projects as item (item.session ? `live-${item.session.tab}` : item.cwd)}
						{@const tab = item.session}
						{@const isOpening = opening && samePath(openingCwd, item.cwd)}
						<li>
							{#if item.active}
								<!-- The open project is a card that contains its jobs: jobs are the
								     conversations that run inside a project. -->
								<div class="p-card">
									<div class="p-row p-head-row">
										<button
											type="button"
											class="project active"
											aria-current="true"
											onclick={() => onSelectProject(item.cwd)}
										>
											<span class="p-head">
												<span class="p-dot" aria-hidden="true"></span>
												<span class="p-name">{projectName(item.cwd)}</span>
											</span>
											<span class="p-note">
												{shorten(item.cwd)}
												{activeSummary.category === 'working' ? ' · working' : ''}
											</span>
										</button>
										<button
											type="button"
											class="p-close"
											aria-label={`Close ${projectName(item.cwd)}`}
											onclick={() => onCloseProject(item.cwd)}>×</button
										>
									</div>
									<div class="jobs">
										<div class="jobs-head">
											<h3>Jobs</h3>
											<span class="tools">
												<button type="button" class="mini" {disabled} onclick={() => void session.newSession()}
													>New job</button
												>
												<button
													type="button"
													class="mini"
													disabled={disabled || session.forking || session.items.length === 0}
													onclick={() => void session.forkSession(false)}
													title="Branch this conversation into a copy">Branch</button
												>
												<button
													type="button"
													class="mini"
													disabled={disabled || session.forkingWorktree}
													onclick={() => void session.forkWorktree()}
													title="Create a new git worktree and open it in its own workspace tab"
													>{session.forkingWorktree ? 'Worktree…' : 'Worktree'}</button
												>
												<button
													type="button"
													class="mini"
													disabled={session.closed}
													onclick={() => void session.listSessions()}
													title="Refresh the job list">Refresh</button
												>
											</span>
										</div>
										{#if session.items.length > 0}
											<div class="notes-row">
												<span class="j-note">Save field notes</span>
												<span class="tools">
													<button
														type="button"
														class="mini"
														disabled={session.closed}
														onclick={() => void session.exportTranscript('markdown')}
														title="Save conversation as Markdown">Markdown</button
													>
													<button
														type="button"
														class="mini"
														disabled={session.closed}
														onclick={() => void session.exportTranscript('json')}
														title="Save conversation as JSON">JSON</button
													>
												</span>
											</div>
										{/if}
										<p class="s-note jobs-hint">each job is one conversation in this project</p>
										<div
											class={[
												'job',
												'live',
												{
													idle: activeSummary.category === 'ready',
													issue: activeSummary.category === 'error'
												}
											]}
										>
											<div class="j-name">
												<span class="j-title" title={jobs.openTitle}>{jobs.openTitle}</span>
												{#if jobs.openReference}<span class="j-ref">#{jobs.openReference}</span>{/if}
											</div>
											<div class="j-note">
												{#if activeSummary.category !== 'ready'}
													<span
														class={[
															'dot',
															{
																still: activeSummary.category === 'error',
																fail: activeSummary.category === 'error'
															}
														]}
														aria-hidden="true"
													></span>
												{/if}
												{jobStatus}
											</div>
										</div>
										<ul class="saved">
											{#each jobs.saved as saved (saved.id)}
												<li>
													<button
														type="button"
														{disabled}
														onclick={() => void session.resumeSession(saved.id)}
														title={`Resume “${saved.title}”${saved.reference ? ` (#${saved.reference})` : ''}`}
													>
														<span class="j-name">
															<span class="j-title">{saved.title}</span>
															{#if saved.reference}<span class="j-ref">#{saved.reference}</span>{/if}
														</span>
														<span class="j-note saved-meta">
															<span>{saved.turns} {saved.turns === 1 ? 'turn' : 'turns'} · {saved.age}</span>
															<span class="saved-model" title={saved.model}>{saved.model}</span>
														</span>
													</button>
												</li>
											{:else}
												<li class="j-note plain">no other jobs yet</li>
											{/each}
										</ul>
									</div>
								</div>
							{:else}
								{@const tabSummary = tab ? describeJob(tab) : null}
								<div class="p-row idle">
									<button
										type="button"
										class="project"
										disabled={opening}
										onclick={() => onSelectProject(item.cwd)}
										title={tab
											? `Switch to ${projectName(item.cwd)}`
											: `Open ${projectName(item.cwd)}`}
									>
										<span class="p-main">
											<span class="p-head">
												<svg class="p-ico" viewBox="0 0 24 24" aria-hidden="true"
													><path
														d="M3.5 7.2c0-1 .8-1.7 1.7-1.7h4.2l2 2.2h7.4c1 0 1.7.8 1.7 1.7v8.4c0 1-.8 1.7-1.7 1.7H5.2c-1 0-1.7-.8-1.7-1.7z"
														fill="none"
														stroke="currentColor"
														stroke-width="1.7"
														stroke-linejoin="round"
													/></svg
												>
												<span class="p-name">{projectName(item.cwd)}</span>
												{#if tabSummary && tabSummary.category !== 'ready'}
													<span
														class={['p-stat-dot', tabSummary.category]}
														title={tabSummary.statusLabel}
														aria-hidden="true"
													></span>
												{/if}
											</span>
											<span class="p-note">
												{shorten(item.cwd)}
												{#if isOpening}
													· opening…
												{:else if tabSummary && tabSummary.category !== 'ready'}
													· {tabSummary.compactStatus}
												{/if}
											</span>
										</span>
										<span class="p-go" aria-hidden="true">›</span>
									</button>
									<button
										type="button"
										class="p-close"
										disabled={isOpening}
										aria-label={`Close ${projectName(item.cwd)}`}
										onclick={() => onCloseProject(item.cwd)}>×</button
									>
								</div>
							{/if}
						</li>
					{/each}
				</ul>
			</section>
		</div>
	{:else}
		<div
			id="rail-panel-jobs"
			role="tabpanel"
			aria-labelledby="rail-tab-jobs"
			class="rail-panel"
		>
			<JobsOverview
				{sessions}
				activeTab={session.tab}
				{opening}
				{onSelectJob}
				{onInterruptJob}
				{onDismissIssue}
				{onReopenJob}
				{onCloseJob}
				onNewProject={onNewTab}
			/>
		</div>
	{/if}
</aside>

<style>
	.rail {
		min-width: 0;
		min-height: 0;
		height: 100%;
		overflow-x: hidden;
		overflow-y: auto;
		overscroll-behavior: contain;
		color: var(--cloth-ink);
		padding: 16px 12px 28px;
		display: grid;
		grid-template-columns: minmax(0, 1fr);
		gap: 20px;
		align-content: start;
		border-right: 1px solid var(--cloth-deep);
	}

	.brand {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 2px 2px 0;
		user-select: none;
	}

	.brand-duck {
		width: 27px;
		height: 27px;
		flex: none;
		display: block;
	}

	.brand-name {
		font-family: var(--font-serif);
		font-weight: 700;
		font-size: 1.1875rem;
		letter-spacing: -0.01em;
		color: #f2f6f8;
	}

	.rail-top {
		display: grid;
		gap: 12px;
	}

	.rail-tabs {
		position: relative;
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 4px;
		padding: 3px;
		border-radius: 10px;
		background: var(--cloth-deep);
		border: 1px solid rgba(219, 228, 233, 0.16);
	}

	.rail-slider {
		position: absolute;
		top: 3px;
		bottom: 3px;
		left: 3px;
		width: calc((100% - 10px) / 2);
		border-radius: 7px;
		background: var(--cloth-card);
		border: 1px solid rgba(127, 179, 201, 0.45);
		transition: transform 220ms cubic-bezier(0.22, 1, 0.36, 1);
		pointer-events: none;
	}

	.rail-slider.jobs {
		transform: translateX(calc(100% + 4px));
	}

	.rail-tab {
		position: relative;
		z-index: 1;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		gap: 6px;
		padding: 6px 8px;
		border-radius: 7px;
		border: 1px solid transparent;
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--cloth-dim);
		transition: color 120ms ease-out;
	}

	.rail-tab:hover {
		color: var(--cloth-ink);
	}

	.rail-tab.active {
		color: var(--cloth-ink);
	}

	.tab-dot {
		width: 6px;
		height: 6px;
		border-radius: 50%;
		flex: none;
		background: var(--duck);
	}

	.tab-dot.error {
		background: var(--cloth-fail);
	}

	.tab-dot.working {
		animation: pulse 1.1s ease-out infinite alternate;
	}

	.tab-badge {
		font-family: var(--font-mono);
		font-size: 0.65625rem;
		font-weight: 500;
		line-height: 1;
		padding: 2px 6px;
		border-radius: 999px;
		background: rgba(240, 248, 252, 0.09);
		color: var(--cloth-dim);
	}

	.tab-badge.input {
		background: var(--duck);
		color: #2b240f;
		font-weight: 700;
	}

	.tab-badge.error {
		background: var(--cloth-fail);
		color: #26110e;
		font-weight: 700;
	}

	.rail-panel {
		display: grid;
		gap: 20px;
		align-content: start;
	}

	section,
	.projects,
	.projects li,
	.p-card,
	.jobs,
	.job,
	.saved,
	.saved button,
	.project,
	.p-main {
		grid-template-columns: minmax(0, 1fr);
	}

	section {
		display: grid;
		gap: 8px;
		overflow-wrap: anywhere;
	}

	h2 {
		margin: 0;
		font-size: 0.6875rem;
		font-weight: 600;
		letter-spacing: 0.14em;
		text-transform: uppercase;
		color: var(--cloth-dim);
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		min-height: 22px;
	}

	.tools {
		margin-left: auto;
		display: inline-flex;
		gap: 6px;
		flex-wrap: wrap;
	}

	.notes-row {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		margin-top: 6px;
	}

	.mini {
		font-size: 0.71875rem;
		font-weight: 500;
		color: var(--cloth-ink);
		border: 1px solid rgba(219, 228, 233, 0.35);
		border-radius: 999px;
		padding: 2px 9px;
		letter-spacing: 0;
		text-transform: none;
		transition:
			border-color 120ms ease-out,
			background-color 120ms ease-out;
	}

	.mini:hover:not(:disabled) {
		border-color: rgba(219, 228, 233, 0.7);
		background: rgba(240, 248, 252, 0.06);
	}

	/* projects and the jobs inside them */
	.projects {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		gap: 6px;
	}

	.projects li {
		display: grid;
		gap: 4px;
	}

	.p-row {
		display: flex;
		align-items: stretch;
		gap: 4px;
	}

	.p-row.idle {
		border: 1px solid rgba(219, 228, 233, 0.28);
		border-radius: 9px;
		background: rgba(240, 248, 252, 0.06);
		transition:
			border-color 120ms ease-out,
			background-color 120ms ease-out;
	}

	.p-row.idle:has(> .project:hover:not(:disabled)),
	.p-row.idle:has(> .project:focus-visible) {
		background: rgba(240, 248, 252, 0.13);
		border-color: rgba(219, 228, 233, 0.62);
	}

	.p-row.idle .project:disabled {
		opacity: 0.72;
		cursor: wait;
	}

	/* The open project is the card that holds its jobs. */
	.p-card {
		display: grid;
		gap: 10px;
		padding: 9px 10px 10px;
		border: 1px solid rgba(127, 179, 201, 0.45);
		border-radius: 10px;
		background: var(--cloth-card);
	}

	.p-head-row {
		padding-bottom: 8px;
		border-bottom: 1px solid rgba(219, 228, 233, 0.14);
	}

	.p-card .project {
		padding: 2px 3px;
		cursor: default;
	}

	.p-card .project.active {
		background: transparent;
		border-color: transparent;
	}

	.project {
		flex: 1;
		min-width: 0;
		display: grid;
		gap: 2px;
		text-align: left;
		padding: 8px 4px 8px 10px;
		border: 1px solid transparent;
		border-radius: 9px;
	}

	.p-row.idle .project {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 8px 4px 8px 10px;
	}

	.p-main {
		flex: 1;
		min-width: 0;
		display: grid;
		gap: 2px;
	}

	.p-head {
		display: flex;
		align-items: center;
		gap: 7px;
		min-width: 0;
	}

	.p-dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--duck);
		flex: none;
	}

	.p-ico {
		width: 14px;
		height: 14px;
		flex: none;
		color: var(--cloth-dim);
	}

	.p-go {
		flex: none;
		color: var(--cloth-dim);
		font-size: 0.9375rem;
		line-height: 1;
		transition:
			color 120ms ease-out,
			transform 120ms ease-out;
	}

	.p-row.idle:has(> .project:hover) .p-go,
	.p-row.idle:has(> .project:hover) .p-ico {
		color: var(--cloth-ink);
	}

	.p-row.idle:has(> .project:hover) .p-go {
		transform: translateX(1px);
	}

	.p-name {
		font-family: var(--font-serif);
		font-size: 0.875rem;
		font-weight: 600;
		line-height: 1.3;
		color: var(--cloth-ink);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.p-note {
		font-size: 0.6875rem;
		color: var(--cloth-mut);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.project.active .p-note {
		color: var(--cloth-dim);
	}

	.p-close {
		flex: none;
		align-self: center;
		width: 22px;
		height: 22px;
		margin-right: 4px;
		border-radius: 6px;
		color: var(--cloth-mut);
		font-size: 0.875rem;
		line-height: 1;
		opacity: 0.55;
		transition:
			opacity 120ms ease-out,
			background-color 120ms ease-out,
			color 120ms ease-out;
	}

	.p-card .p-close {
		margin-right: 0;
		opacity: 0.45;
	}

	.projects li:hover .p-close,
	.p-close:focus-visible {
		opacity: 1;
	}

	.p-close:hover {
		color: var(--cloth-ink);
		background: rgba(240, 248, 252, 0.1);
	}

	.open {
		display: flex;
		align-items: center;
		gap: 9px;
		padding: 9px 11px;
		border: 1px dashed rgba(219, 228, 233, 0.45);
		border-radius: 9px;
		background: rgba(240, 248, 252, 0.04);
		font-size: 0.78125rem;
		font-weight: 500;
		color: var(--cloth-ink);
		width: 100%;
		transition:
			border-color 120ms ease-out,
			background-color 120ms ease-out;
	}

	.open:hover:not(:disabled) {
		background: rgba(240, 248, 252, 0.1);
		border-color: rgba(219, 228, 233, 0.78);
	}

	.open:disabled {
		opacity: 0.65;
		cursor: wait;
	}

	.open svg {
		width: 15px;
		height: 15px;
		flex: none;
		color: var(--cloth-dim);
	}

	/* jobs: one connector line down from the project card */
	.jobs {
		display: grid;
		gap: 8px;
		margin-left: 5px;
		padding-left: 10px;
		border-left: 1px solid rgba(219, 228, 233, 0.24);
	}

	.jobs-head {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		min-height: 20px;
	}

	.jobs-head h3 {
		margin: 0;
		font-size: 0.6875rem;
		font-weight: 600;
		letter-spacing: 0.14em;
		text-transform: uppercase;
		color: var(--cloth-dim);
	}

	.s-note {
		margin: 0;
		font-size: 0.6875rem;
		color: var(--cloth-mut);
	}

	.jobs-hint {
		margin: -4px 0 0;
	}

	.job,
	.saved button {
		display: grid;
		gap: 3px;
		text-align: left;
	}

	.job {
		padding: 9px 11px;
		border: 1px solid rgba(232, 178, 26, 0.45);
		border-radius: 8px;
		background: var(--cloth-job);
	}

	.job.idle {
		border-color: rgba(219, 228, 233, 0.2);
		background: var(--cloth-job);
	}

	.j-name {
		display: flex;
		align-items: baseline;
		gap: 6px;
	}

	.j-ref {
		flex: none;
		white-space: nowrap;
		font-family: var(--font-mono);
		font-size: 0.625rem;
		color: var(--cloth-mut);
	}

	.j-title {
		font-family: var(--font-serif);
		font-size: 0.84375rem;
		font-weight: 600;
		line-height: 1.3;
		color: var(--cloth-ink);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	.job.idle .j-title,
	.saved .j-title {
		color: var(--cloth-ink);
	}

	.j-note {
		display: flex;
		align-items: center;
		gap: 6px;
		font-size: 0.6875rem;
		color: var(--cloth-dim);
	}

	.job.idle .j-note {
		color: var(--cloth-mut);
	}

	.j-note.plain {
		padding: 2px 4px;
	}

	.dot {
		flex: none;
		width: 6px;
		height: 6px;
		border-radius: 50%;
		background: var(--duck);
		animation: pulse 1.1s ease-out infinite alternate;
	}

	.dot.fail {
		background: var(--cloth-fail);
	}

	.dot.still {
		animation: none;
	}

	.job.issue {
		border-color: rgba(235, 131, 118, 0.58);
	}

	.p-stat-dot {
		margin-left: auto;
		width: 6px;
		height: 6px;
		border-radius: 50%;
		flex: none;
		background: var(--duck);
	}

	.p-stat-dot.error {
		background: var(--cloth-fail);
	}

	.p-stat-dot.working {
		animation: pulse 1.1s ease-out infinite alternate;
	}

	@media (prefers-reduced-motion: reduce) {
		.tab-dot.working,
		.p-stat-dot.working,
		.dot {
			animation: none;
		}
		.rail-tab,
		.rail-slider {
			transition: none;
		}
	}

	:global(:root[data-reduced-motion='true']) .tab-dot.working,
	:global(:root[data-reduced-motion='true']) .p-stat-dot.working,
	:global(:root[data-reduced-motion='true']) .dot {
		animation: none;
	}

	:global(:root[data-reduced-motion='true']) .rail-tab,
	:global(:root[data-reduced-motion='true']) .rail-slider {
		transition: none;
	}

	@keyframes pulse {
		from {
			opacity: 1;
		}
		to {
			opacity: 0.35;
		}
	}

	.saved {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		gap: 4px;
	}

	.saved button {
		width: 100%;
		padding: 8px 10px;
		border: 1px solid rgba(219, 228, 233, 0.16);
		border-radius: 8px;
		background: rgba(240, 248, 252, 0.04);
		transition:
			border-color 120ms ease-out,
			background-color 120ms ease-out;
	}

	.saved button:hover:not(:disabled) {
		background: rgba(240, 248, 252, 0.1);
		border-color: rgba(219, 228, 233, 0.48);
	}

	.saved .j-note {
		color: var(--cloth-mut);
	}

	.saved-meta {
		display: block;
	}

	.saved-model {
		display: block;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
