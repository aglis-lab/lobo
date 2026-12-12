// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

const repo = 'https://github.com/aglis-lab/lobo';

// Static site: the landing page is `src/pages/index.astro`, the docs live under `/docs/`
// (`src/content/docs/docs/`). Deployed to Cloudflare as static assets (see `wrangler.jsonc`).
export default defineConfig({
	site: 'https://lobo.kinetistack.com',
	trailingSlash: 'always',
	integrations: [
		starlight({
			title: 'Lobo',
			description:
				'Declarative Rust UI for desktop, web and mobile: Flutter-style widgets, fine-grained signals, rendering off the UI thread.',
			logo: { light: './src/assets/logo-light.svg', dark: './src/assets/logo-dark.svg' },
			favicon: '/favicon.svg',
			social: [{ icon: 'github', label: 'GitHub', href: repo }],
			editLink: { baseUrl: `${repo}/edit/main/landing-page/` },
			customCss: ['./src/styles/starlight.css'],
			lastUpdated: true,
			sidebar: [
				{
					label: 'Getting started',
					items: [
						{ label: 'Introduction', slug: 'docs/getting-started/introduction' },
						{ label: 'Installation', slug: 'docs/getting-started/installation' },
						{ label: 'Your first app', slug: 'docs/getting-started/first-app' },
					],
				},
				{
					label: 'Guides',
					items: [
						{ label: 'Widgets and ui!', slug: 'docs/guides/widgets' },
						{ label: 'Layout', slug: 'docs/guides/layout' },
						{ label: 'State and signals', slug: 'docs/guides/state' },
						{ label: 'Async and background work', slug: 'docs/guides/async' },
						{ label: 'Navigation and overlays', slug: 'docs/guides/navigation' },
						{ label: 'Text input and forms', slug: 'docs/guides/forms' },
						{ label: 'Lists and scrolling', slug: 'docs/guides/lists' },
						{ label: 'Animation', slug: 'docs/guides/animation' },
						{ label: 'Theming', slug: 'docs/guides/theming' },
						{ label: 'Accessibility', slug: 'docs/guides/accessibility' },
						{ label: 'Drag and drop, docking', slug: 'docs/guides/docking' },
					],
				},
				{
					label: 'Widgets',
					items: [{ label: 'Widget catalog', slug: 'docs/widgets/catalog' }],
				},
				{
					label: 'Platforms',
					items: [
						{ label: 'Desktop', slug: 'docs/platforms/desktop' },
						{ label: 'Web', slug: 'docs/platforms/web' },
						{ label: 'iOS and Android', slug: 'docs/platforms/mobile' },
					],
				},
				{
					label: 'Architecture',
					items: [
						{ label: 'Overview', slug: 'docs/architecture/overview' },
						{ label: 'Rendering', slug: 'docs/architecture/rendering' },
					],
				},
				{
					label: 'Project',
					items: [
						{ label: 'Status', slug: 'docs/project/status' },
						{ label: 'Contributing', slug: 'docs/project/contributing' },
					],
				},
			],
		}),
	],
});
