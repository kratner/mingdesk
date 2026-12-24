// Snapshots on the board: save one, switch to one (named ones are layouts, a click each), put one back, and the offer to bring the desk back after a restart.

import { useCallback, useEffect, useState } from 'react';
import { deleteSnapshot, dismissSnapshot, getSnapshots, restoreSnapshot, takeSnapshot, watchSnapshots } from './api';
import type { Snapshots, SnapshotSummary } from './types';

const windows = (n: number) => `${n} ${n === 1 ? 'window' : 'windows'}`;

function when(ms: number): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
  if (d.toDateString() === new Date().toDateString()) return `today, ${time}`;
  return `${d.toLocaleDateString([], { month: 'short', day: 'numeric' })}, ${time}`;
}

function title(s: SnapshotSummary): string {
  if (s.name) return s.name;
  if (s.current) return 'Automatic, this session';
  return s.automatic ? 'Automatic, before a restart' : 'Snapshot';
}

const CLOSE_KEY = 'mingdesk.closeUnused';
function closesUnused(): boolean {
  try {
    return localStorage.getItem(CLOSE_KEY) === 'yes';
  } catch {
    return false;
  }
}

export function SnapshotBar({ onError }: { onError: (e: string | null) => void }) {
  const [data, setData] = useState<Snapshots | null>(null);
  const [open, setOpen] = useState(false);
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState('');
  const [deleting, setDeleting] = useState<number | null>(null);
  // The result stays until it's closed; closing it is remembered by the restore it belongs to.
  const [closed, setClosed] = useState(false);
  const [closeUnused, setCloseUnused] = useState(closesUnused);

  const refresh = useCallback(() => {
    getSnapshots().then(setData, (e) => onError(String(e)));
  }, [onError]);

  useEffect(() => {
    let stopped = false;
    let stop: (() => void) | undefined;
    refresh();
    watchSnapshots(refresh).then((f) => (stopped ? f() : (stop = f)));
    return () => {
      stopped = true;
      stop?.();
    };
  }, [refresh]);

  if (!data?.supported) return null;

  const run = (f: () => Promise<void>) => async () => {
    onError(null);
    try {
      await f();
    } catch (e) {
      onError(String(e));
    }
  };
  const restore = (id: number, close = closeUnused) =>
    run(async () => {
      setClosed(false);
      await restoreSnapshot(id, close);
    });

  const { restore: progress, snapshots } = data;
  const busy = progress !== null && !progress.done;
  const layouts = snapshots.filter((s) => s.name).sort((a, b) => a.name!.localeCompare(b.name!));
  const updates = layouts.some((s) => s.name!.toLowerCase() === name.trim().toLowerCase());
  const offer = snapshots.find((s) => s.id === data.offer);

  return (
    <section className="snaps" aria-label="Snapshots">
      {offer && !busy && (
        <div className="snaps-offer" role="status">
          <span>
            <strong>Bring your desk back?</strong> {windows(offer.windows)} from before the restart, {when(offer.taken)}.
          </span>
          <button type="button" className="small primary" onClick={restore(offer.id, false)}>
            Restore
          </button>
          <button type="button" className="link" onClick={run(() => dismissSnapshot(offer.id))}>
            Not now
          </button>
        </div>
      )}
      <div className="snaps-head">
        <span className="label">Snapshots</span>
        {naming ? (
          <form
            className="rename"
            onSubmit={(e) => {
              e.preventDefault();
              setNaming(false);
              run(() => takeSnapshot(name.trim()))();
            }}
          >
            <input
              autoFocus
              aria-label="Snapshot name"
              placeholder="Name, e.g. Editing"
              value={name}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => e.key === 'Escape' && setNaming(false)}
            />
            <button type="submit" className="small primary" title={updates ? 'Replaces what is saved under this name' : undefined}>
              {updates ? 'Update' : 'Save'}
            </button>
          </form>
        ) : (
          <button
            type="button"
            className="small"
            title="Save which apps are open and where their windows sit"
            onClick={() => {
              setName('');
              setNaming(true);
            }}
          >
            Save Snapshot
          </button>
        )}
        {snapshots.length > 0 && (
          <button type="button" className="link" aria-expanded={open} onClick={() => setOpen(!open)}>
            {open ? 'Hide' : `Show ${snapshots.length} saved`}
          </button>
        )}
        {progress && (busy || !closed) && (
          <span className="meta" role="status">
            {busy
              ? `Restoring: ${progress.placed} of ${windows(progress.total)} back…`
              : `${progress.placed} of ${windows(progress.total)} in place.${progress.closing.length ? ` Asked to close: ${progress.closing.join(', ')}.` : ''}`}
          </span>
        )}
        {progress?.done && !closed && (
          <button type="button" className="link" onClick={() => setClosed(true)}>
            OK
          </button>
        )}
      </div>
      {layouts.length > 0 && (
        <div className="snaps-layouts">
          <span className="label">Switch to</span>
          {layouts.map((s) => (
            <button key={s.id} type="button" className="small" disabled={busy} title={s.apps.join(', ')} onClick={restore(s.id)}>
              {s.name}
            </button>
          ))}
          <label title="Apps that aren't in the snapshot are asked to close; they can still ask you to save. Off: they stay open, behind.">
            <input
              type="checkbox"
              checked={closeUnused}
              onChange={(e) => {
                setCloseUnused(e.target.checked);
                try {
                  localStorage.setItem(CLOSE_KEY, e.target.checked ? 'yes' : 'no');
                } catch {
                  /* not kept; fine */
                }
              }}
            />
            Close unused apps
          </label>
        </div>
      )}
      {progress?.done && !closed && progress.missing.length > 0 && (
        <ul className="snaps-missing" aria-label="Windows that didn't come back">
          {progress.missing.map((m, i) => (
            <li key={i}>
              {m.app}
              {m.title && `, “${m.title}”`}: {m.why}
            </li>
          ))}
        </ul>
      )}
      {open && (
        <ul className="snaps-list">
          {snapshots.map((s) => (
            <li key={s.id}>
              <strong>{title(s)}</strong>
              <span className="meta">
                {when(s.taken)} · {windows(s.windows)}
              </span>
              <span className="meta apps" title={s.apps.join(', ')}>
                {s.apps.join(', ')}
              </span>
              <button type="button" className="small" disabled={busy} onClick={restore(s.id, closeUnused && s.name !== null)}>
                Restore
              </button>
              {deleting === s.id ? (
                <>
                  <button type="button" className="small danger" onClick={run(() => deleteSnapshot(s.id))}>
                    Delete it
                  </button>
                  <button type="button" className="link" onClick={() => setDeleting(null)}>
                    Keep
                  </button>
                </>
              ) : (
                <button type="button" className="link" aria-label={`Delete ${title(s)}`} onClick={() => setDeleting(s.id)}>
                  Delete
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
