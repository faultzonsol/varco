// macOS: `Notification` for WKWebView, which has none. The app asks the person, keeps
// the answers and shows the banners; this is what the page sees. It runs before the page, in
// the main frame alone: a frame has none.
(function () {
  if (window.Notification) return;
  var sites = {}, live = new Map(), asked = new Map();
  var post = window.ipc.postMessage.bind(window.ipc), json = JSON.stringify;
  var tell = function (what) { post(json({ notify: what })); };
  var number = function () { return Math.floor(Math.random() * 9007199254740000) + 1; };
  var state = function () {
    if (!sites || !window.isSecureContext || location.origin === 'null') return 'denied';
    var own = Object.prototype.hasOwnProperty.call(sites, location.origin);
    return own ? (sites[location.origin] ? 'granted' : 'denied') : 'default';
  };
  var fire = function (to, type, cancelable) { to.dispatchEvent(new Event(type, { cancelable: !!cancelable })); };
  var hidden = new WeakMap();

  class Notification extends EventTarget {
    constructor(title, options) {
      if (!arguments.length) throw new TypeError('Notification requires a title');
      super();
      var o = options || {}, id = number(), at = this;
      if (o.actions && o.actions.length) throw new TypeError('Actions are only supported for persistent notifications.');
      if (o.renotify && !o.tag) throw new TypeError('renotify requires a tag');
      var icon = '';
      try { if (o.icon) icon = new URL(o.icon, document.baseURI).href; } catch (e) {}
      hidden.set(this, {
        id: id, over: false, on: {},
        title: String(title), body: o.body === undefined ? '' : String(o.body), tag: o.tag === undefined ? '' : String(o.tag),
        icon: icon, dir: o.dir || 'auto', lang: o.lang === undefined ? '' : String(o.lang),
        data: o.data === undefined ? null : o.data, silent: o.silent === undefined ? null : o.silent,
        renotify: !!o.renotify, requireInteraction: !!o.requireInteraction, timestamp: o.timestamp || Date.now(),
      });
      var mine = hidden.get(this);
      if (state() !== 'granted') {
        mine.over = true;
        setTimeout(function () { fire(at, 'error'); });
        return;
      }
      live.set(id, this);
      picture(icon).then(function (image) {
        if (mine.over) return;
        tell({ show: {
          id: id, title: mine.title, body: mine.body, tag: mine.tag, renotify: mine.renotify,
          silent: mine.silent === true, sticky: mine.requireInteraction, icon: image,
        } });
      });
    }
    close() {
      var mine = hidden.get(this), at = this;
      if (mine.over) return;
      mine.over = true;
      live.delete(mine.id);
      tell({ close: mine.id });
      setTimeout(function () { fire(at, 'close'); });
    }
    static get permission() { return state(); }
    static get maxActions() { return 0; }
    static requestPermission(callback) {
      return new Promise(function (resolve) {
        var done = function () { var s = state(); if (typeof callback === 'function') callback(s); resolve(s); };
        var gesture = navigator.userActivation && navigator.userActivation.isActive;
        if (state() !== 'default' || !gesture) return setTimeout(done);
        var id = number();
        asked.set(id, done);
        tell({ ask: id });
      });
    }
  }
  ['title', 'body', 'tag', 'icon', 'dir', 'lang', 'data', 'silent', 'renotify', 'requireInteraction', 'timestamp'].forEach(function (name) {
    Object.defineProperty(Notification.prototype, name, { configurable: true, enumerable: true, get: function () { return hidden.get(this)[name]; } });
  });
  ['click', 'show', 'error', 'close'].forEach(function (type) {
    Object.defineProperty(Notification.prototype, 'on' + type, {
      configurable: true, enumerable: true,
      get: function () { return hidden.get(this).on[type] || null; },
      set: function (f) {
        var mine = hidden.get(this), at = this;
        if (!(type in mine.on)) this.addEventListener(type, function (e) { if (mine.on[type]) mine.on[type].call(at, e); });
        mine.on[type] = typeof f === 'function' ? f : null;
      },
    });
  });

  // The icon as RGBA, no larger than a banner shows it; none when it can't be read.
  function picture(url) {
    if (!url) return Promise.resolve(null);
    return new Promise(function (resolve) {
      var image = new Image();
      setTimeout(function () { resolve(null); }, 5000);
      image.crossOrigin = 'anonymous';
      image.onerror = function () { resolve(null); };
      image.onload = function () {
        try {
          var by = Math.min(1, 192 / Math.max(image.naturalWidth, image.naturalHeight));
          var canvas = document.createElement('canvas');
          canvas.width = Math.max(1, Math.round(image.naturalWidth * by));
          canvas.height = Math.max(1, Math.round(image.naturalHeight * by));
          var ctx = canvas.getContext('2d');
          ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
          var rgba = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
          resolve([canvas.width, canvas.height, Array.from(rgba)]);
        } catch (e) { resolve(null); }
      };
      image.src = url;
    });
  }

  if (navigator.permissions && navigator.permissions.query) {
    var query = navigator.permissions.query.bind(navigator.permissions);
    navigator.permissions.query = function (what) {
      if (!what || what.name !== 'notifications') return query(what);
      var s = state(), status = new EventTarget();
      status.name = 'notifications';
      status.state = s === 'default' ? 'prompt' : s;
      status.onchange = null;
      return Promise.resolve(status);
    };
  }

  // Leaving the page takes its question away; the banners stay, and a click brings the tab.
  addEventListener('pagehide', function () {
    asked.forEach(function (done, id) { tell({ gone: id }); done(); });
    asked.clear();
  });

  Object.defineProperty(window, 'Notification', { configurable: true, writable: true, value: Notification });
  Object.defineProperty(window, '__siteNotifications', { value: Object.freeze({
    sites: function (all) { sites = all; },
    asked: function (id) { var done = asked.get(id); asked.delete(id); if (done) done(); },
    news: function (id, what) {
      var at = live.get(id), mine = at && hidden.get(at);
      if (!mine || mine.over) return;
      // An app that only says what came after says this too.
      if (what !== 'error' && !mine.seen) { mine.seen = true; fire(at, 'show'); }
      if (what === 'show') return;
      if (what === 'click') return fire(at, 'click', true);
      mine.over = true;
      live.delete(id);
      fire(at, what);
    },
  }) });
})();
