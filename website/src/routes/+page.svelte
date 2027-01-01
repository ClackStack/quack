<script lang="ts">
	import ThumbTabs from '#lib/components/ThumbTabs.svelte';
	import Hero from '#lib/components/Hero.svelte';
	import Privacy from '#lib/components/Privacy.svelte';
	import GrinderComparison from '#lib/components/GrinderComparison.svelte';
	import Session from '#lib/components/Session.svelte';
	import DesktopApp from '#lib/components/DesktopApp.svelte';
	import FieldMarks from '#lib/components/FieldMarks.svelte';
	import Organisations from '#lib/components/Organisations.svelte';
	import Config from '#lib/components/Config.svelte';
	import Install from '#lib/components/Install.svelte';
	import Footer from '#lib/components/Footer.svelte';
</script>

<svelte:head>
	<title>quack · private, open-source coding agent · any model, no leaks</title>
	<meta
		name="description"
		content="An open-source (Apache-2.0) terminal and desktop coding agent built for privacy and performance. Zero external egress with --plucked, minimal documented egress in full mode, tool-call repair, warm prompt caches, and OS sandboxing."
	/>
	<meta property="og:title" content="quack · private, open-source coding agent · any model, no leaks" />
	<meta
		property="og:description"
		content="An open-source coding agent for local servers, open-model APIs, Claude and GPT. Zero external egress with --plucked; zero telemetry or hidden uploads in every build."
	/>
	<meta property="og:type" content="website" />
	<link rel="canonical" href="https://quack.clackstack.dev/" />
	<meta property="og:url" content="https://quack.clackstack.dev/" />
</svelte:head>

<a
	href="#privacy"
	class="sr-only focus:not-sr-only focus:fixed focus:top-3 focus:left-3 focus:z-50 focus:bg-duck focus:text-on-tint focus:px-4 focus:py-2 focus:rounded-lg"
	>Skip to content</a
>
<ThumbTabs />
<main class="bg-wash pb-6">
	<Hero />
	<Privacy />
	<GrinderComparison />
	<Session />
	<DesktopApp />
	<FieldMarks />
	<Organisations />
	<Config />
	<Install />
</main>
<Footer />
