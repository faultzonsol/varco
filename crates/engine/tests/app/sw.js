importScripts('names.js');
const events = [];
let visit;

oninstall = event => {
  events.push('install ' + registration.installing.state);
  event.waitUntil(caches.open(name).then(cache => cache.addAll(['./', 'data.txt'])).then(() => skipWaiting()));
};

onactivate = event => {
  events.push('activate ' + registration.active.state);
  event.waitUntil((async () => {
    for (const other of await caches.keys()) if (other !== name) await caches.delete(other);
    await clients.claim();
  })());
};

const made = {
  'late.js': () => new Response("window.late = 'worker'", { headers: { 'content-type': 'text/javascript' } }),
  'made': async request => new Response(request.method + ' ' + request.mode + ' ' + await request.text(),
    { status: 201, headers: { 'x-made': 'yes' } }),
  'streamed': () => new Response(new ReadableStream({
    async start(controller) {
      for (const word of ['one ', 'two ', 'three']) {
        await new Promise(done => setTimeout(done, 20));
        controller.enqueue(new TextEncoder().encode(word));
      }
      controller.close();
    },
  })),
  'broken': () => Promise.reject(new Error('no')),
  'nothing': () => 1,
  'hop': request => fetch(request),
};

onfetch = event => {
  const { mode, url } = event.request;
  if (mode === 'navigate') visit = [event.request.destination, event.clientId, event.resultingClientId];
  const file = new URL(url).pathname.replace('/app/', '');
  if (made[file]) event.respondWith(made[file](event.request));
  else if (file !== 'network')
    event.respondWith(caches.match(event.request, { ignoreSearch: true }).then(kept => kept || fetch(event.request)));
};

onmessage = event => {
  const { source, data } = event;
  event.waitUntil(clients.matchAll().then(all => source.postMessage([
    name, events, data.word, data.bytes.length, source.type, source.frameType,
    all.map(client => client.url === source.url && client.id === source.id && client instanceof WindowClient),
    visit && [visit[0], visit[1], visit[2] === source.id], registration.active.state, registration.scope.replace(location.origin, ''),
  ])));
};
