/** @template T @typedef {import("./wails.js").Answer<T>} Answer */

/** @template T
 * @param {(name: string, listener: (incoming: {data: any}) => void) => () => void} subscribe
 * @param {string} event @param {() => Promise<Answer<T>>} snapshot @param {(value: T | undefined) => void} apply
 * @param {{accepts?: (data: any) => boolean, settle?: (answer: Answer<T>, live: boolean) => void}} [options] */
export function followWith(subscribe, event, snapshot, apply, { accepts = () => true, settle } = {}) {
  let events = 0;
  let stopped = false;
  const off = subscribe(event, (incoming) => {
    if (stopped || !accepts(incoming.data)) return;
    events++;
    apply(incoming.data);
  });
  const refresh = () => {
    const before = events;
    snapshot().then((answer) => {
      if (stopped) return;
      const live = events !== before;
      if (settle) settle(answer, live);
      else if (!live) apply(answer.ok ? answer.value : undefined);
    });
  };
  refresh();
  return {
    stop: () => {
      stopped = true;
      off();
    },
    refresh,
  };
}
