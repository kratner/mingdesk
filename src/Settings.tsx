// MingDesk's settings. The OS keeps the sign-in one, so it's read fresh each time the panel opens.

import { useEffect, useState } from 'react';
import { setStartsAtSignIn, startsAtSignIn } from './desk/api';

export function Settings({ onClose }: { onClose: () => void }) {
  const [signIn, setSignIn] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    startsAtSignIn().then(setSignIn, (e) => setError(String(e)));
  }, []);

  async function change(on: boolean) {
    setError(null);
    try {
      await setStartsAtSignIn(on);
      setSignIn(await startsAtSignIn());
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <section className="settings" aria-labelledby="settings-title">
      <div className="settings-head">
        <h2 id="settings-title">Settings</h2>
        <button type="button" className="link" onClick={onClose}>
          Close
        </button>
      </div>
      <label className="option">
        <input type="checkbox" checked={signIn ?? false} disabled={signIn === null} onChange={(e) => change(e.target.checked)} />
        <span>
          Start MingDesk when I sign in
          <span className="meta">It waits in the background, and opens only to offer your desk back after a restart.</span>
        </span>
      </label>
      {error && (
        <p className="banner danger" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
