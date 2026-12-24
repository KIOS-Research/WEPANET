// WEPANET's drafts of unsaved work in the browser. A tab that crashes, is
// killed or is discarded takes its work with it, so the app keeps a copy of
// the project (the bytes of a .wepanet file) in IndexedDB while there is
// something to lose. Each tab has its own draft and holds a Web Lock on it
// for as long as it lives (the browser releases it on a crash too): a draft
// whose lock is free was left behind. Exposes window.euiDrafts:
// put(name, project, bytes), clear(), discard() (clear for good, before a
// reload), list() -> Promise<[{id, name, when}, ...]> (left behind, latest
// first), take(id) -> Promise<{name, project, bytes} | null>, adopt(id) and
// remove(id), used by the Rust app (crates/eui-ui/src/drafts.rs).
(function () {
  let db = null;
  let current = null; // the id of this tab's draft
  let discarded = false;
  const held = new Set(); // the ids this tab holds the lock of
  let chain = Promise.resolve();

  // one after another, so that a put and a clear land in the order asked
  function queue(work) {
    const result = chain.then(work);
    chain = result.catch(() => {});
    return result;
  }

  function store() {
    if (db) return db;
    db = new Promise((resolve, reject) => {
      const req = indexedDB.open('wepanet-drafts', 1);
      req.onupgradeneeded = () => req.result.createObjectStore('drafts', { keyPath: 'id' });
      req.onsuccess = () => {
        // (the user cleared the site's data: opened again when next needed)
        req.result.onclose = () => { db = null; };
        resolve(req.result);
      };
      req.onerror = () => {
        db = null;
        reject(String(req.error));
      };
    });
    return db;
  }

  function run(mode, work) {
    return store().then((d) => new Promise((resolve, reject) => {
      const tx = d.transaction('drafts', mode, { durability: 'strict' });
      const req = work(tx.objectStore('drafts'));
      tx.oncomplete = () => resolve(req.result === undefined ? null : req.result);
      // (a full disk aborts the transaction)
      tx.onabort = () => reject(String(tx.error));
    }));
  }

  // takes the lock of a draft, for as long as the tab lives; false when
  // another tab has it (without Web Locks, always true)
  function hold(id) {
    if (held.has(id) || !navigator.locks) return Promise.resolve(true);
    return new Promise((resolve, reject) => {
      navigator.locks.request('wepanet-draft-' + id, { ifAvailable: true }, (lock) => {
        if (!lock) {
          resolve(false);
          return undefined;
        }
        held.add(id);
        resolve(true);
        return new Promise(() => {});
      }).catch(reject);
    });
  }

  function newId() {
    return window.crypto && crypto.randomUUID
      ? crypto.randomUUID()
      : Date.now().toString(36) + '-' + Math.random().toString(36).slice(2);
  }

  // local time as YYYY-MM-DD HH:MM (the app's font lacks characters that
  // some locales write dates with)
  function when(time) {
    const d = new Date(time);
    const two = (n) => String(n).padStart(2, '0');
    return d.getFullYear() + '-' + two(d.getMonth() + 1) + '-' + two(d.getDate())
      + ' ' + two(d.getHours()) + ':' + two(d.getMinutes());
  }

  async function drop() {
    if (!current) return;
    await run('readwrite', (s) => s.delete(current));
    current = null;
  }

  window.euiDrafts = {
    put: (name, project, bytes) => queue(async () => {
      if (discarded) return;
      if (!current) {
        const id = newId();
        await hold(id);
        current = id;
      }
      await run('readwrite', (s) => s.put({ id: current, name, project, time: Date.now(), bytes }));
    }),
    clear: () => queue(drop),
    discard: () => {
      discarded = true;
      return queue(drop);
    },
    list: () => queue(async () => {
      const all = await run('readonly', (s) => s.getAll());
      const locks = navigator.locks ? (await navigator.locks.query()).held : [];
      const live = new Set(locks.map((l) => l.name));
      return all
        .filter((d) => d.id !== current && !live.has('wepanet-draft-' + d.id))
        .sort((a, b) => b.time - a.time)
        .map((d) => ({ id: d.id, name: d.name, when: when(d.time) }));
    }),
    take: (id) => queue(async () => {
      if (!(await hold(id))) return null;
      const d = await run('readonly', (s) => s.get(id));
      return d && { name: d.name, project: d.project, bytes: d.bytes };
    }),
    adopt: (id) => queue(async () => {
      if (current !== id) await drop();
      current = id;
    }),
    // (not one that another tab has recovered since it was listed)
    remove: (id) => queue(async () => {
      if (await hold(id)) await run('readwrite', (s) => s.delete(id));
    }),
  };
})();
