import type {CloudSetupOutput} from '@sd/ts-client';
import {toast} from '@spacedrive/primitives';
import {useState} from 'react';
import {useSpacedriveClient} from '../contexts/SpacedriveContext';

export function CloudConnectionsButton() {
	const client = useSpacedriveClient();
	const [busy, setBusy] = useState(false);
	return (
		<button
			type="button"
			disabled={busy}
			className="border-app-line bg-app-box text-ink hover:bg-app-hover w-full rounded-lg border px-3 py-2 text-left text-xs disabled:opacity-50"
			onClick={async () => {
				const library = client.getCurrentLibraryId();
				if (!library) {
					toast.error('Choose a library first');
					return;
				}
				const tab = window.open('about:blank', '_blank');
				if (tab) tab.opener = null;
				setBusy(true);
				try {
					const response = await fetch('/cloud/setup', {
						method: 'POST',
						headers: {'Content-Type': 'application/json'},
						credentials: 'same-origin',
						body: JSON.stringify({library_id: library})
					});
					if (!response.ok) throw new Error(await response.text());
					const result: CloudSetupOutput = await response.json();
					if (
						typeof result.url !== 'string' ||
						!result.url.startsWith('/cloud/setup/')
					)
						throw new Error('Invalid cloud setup address');
					if (tab) tab.location.replace(result.url);
					else window.location.assign(result.url);
				} catch (error) {
					tab?.close();
					toast.error(`Could not open cloud connections: ${error}`);
				} finally {
					setBusy(false);
				}
			}}
		>
			{busy ? 'Opening cloud connections…' : 'Cloud connections…'}
		</button>
	);
}
