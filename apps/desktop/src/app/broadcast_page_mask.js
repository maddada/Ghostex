// Broadcast mode's mask inside a Browser tab the user allowed (app/broadcast_page_mask.rs puts
// it in the page). Display only: text nodes show bullets in place of what is masked and get their
// own text back when Broadcast mode turns off; a text box or a rich editor (`contenteditable`:
// mail, chat and document editors) whose text looks private is drawn as dots by CSS, and its text
// is never changed, so what was typed is what gets sent or saved.
//
// The rules are a small subset of the screen detector (packages/gx-chat-core/src/screen_mask/):
// emails, IPv4 addresses (loopback stays), known key prefixes, JWTs, secret link parameters, and
// the values Ghostex passes in (`known`). Keep the prefixes in step with PREFIXES in
// packages/gx-chat-core/src/composer/secret_like.rs.
(function (config) {
  'use strict';
  if (window.__gxBroadcastMask) {
    window.__gxBroadcastMask.update(config);
    return;
  }
  var BULLET = '•';
  var PREFIXES = ['sk-ant-', 'sk-proj-', 'sk-', 'sk_live_', 'sk_test_', 'rk_live_', 'lin_api_',
    'lin_oauth_', 'ghp_', 'gho_', 'ghu_', 'ghs_', 'ghr_', 'github_pat_', 'glpat-', 'xoxb-',
    'xoxp-', 'xoxa-', 'xoxr-', 'xoxs-', 'xapp-', 'npm_', 'hf_', 'AIza', 'gxs_', 'gxo_', 'gxd_'];
  var SKIP = { SCRIPT: 1, STYLE: 1, NOSCRIPT: 1, TEXTAREA: 1, INPUT: 1, TEMPLATE: 1 };
  var escape = function (text) { return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'); };
  var rules = [];
  var originals = new Map();
  var dotted = new Set();
  var writing = false;

  function build(known) {
    var keyPrefixes = PREFIXES.map(escape).join('|');
    rules = [
      { re: /-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END|$)/g, keep: 0 },
      { re: /\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]*/g, keep: 3 },
      { re: new RegExp('(?:^|(?<=[^A-Za-z0-9_]))(?:' + keyPrefixes + ')[A-Za-z0-9_-]{16,}', 'g'), prefix: true },
      { re: /\b(?:AKIA|ASIA)[A-Z0-9]{16}\b/g, keep: 4 },
      { re: /([?&#](?:token|access_token|id_token|refresh_token|key|api_key|apikey|code|sig|signature|secret|password|pass|auth|sk)=)[^&#\s"'<>]+/gi, group: 1 },
      { re: /\b(?:Bearer|Basic|token) +[A-Za-z0-9._~+\/=-]{12,}/g, keepWord: true },
      { re: /[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}/g, keep: 0, email: true },
      { re: /\b(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)\b/g, keep: 0, ip: true },
    ];
    (known || []).filter(function (value) { return value && value.length >= 3; })
      .sort(function (a, b) { return b.length - a.length; })
      .forEach(function (value) {
        rules.push({ re: new RegExp('(?<![A-Za-z0-9_])' + escape(value) + '(?![A-Za-z0-9_])', 'gi'), keep: 0 });
      });
  }

  function bullets(text) {
    var out = '';
    for (var i = 0; i < text.length; i++) {
      var c = text[i];
      out += c === '\n' || c === '@' || c === '.' || c === ':' ? c : BULLET;
    }
    return out;
  }

  function mask(text) {
    var out = text;
    for (var r = 0; r < rules.length; r++) {
      var rule = rules[r];
      rule.re.lastIndex = 0;
      out = out.replace(rule.re, function (match, group) {
        if (rule.ip && (match.indexOf('127.') === 0 || match === '0.0.0.0')) return match;
        if (rule.group) return group + bullets(match.slice(group.length));
        if (rule.keepWord) {
          var space = match.indexOf(' ');
          return match.slice(0, space + 1) + bullets(match.slice(space + 1));
        }
        var keep = rule.keep || 0;
        if (rule.prefix) {
          for (var p = 0; p < PREFIXES.length; p++) {
            if (match.indexOf(PREFIXES[p]) === 0) keep = Math.max(keep, PREFIXES[p].length);
          }
        }
        return match.slice(0, keep) + bullets(match.slice(keep));
      });
    }
    return out;
  }

  // The outermost editable element around `node`, or null when it is not in an editor.
  function editorOf(node) {
    var element = node.nodeType === 1 ? node : node.parentElement;
    if (!element || !element.isContentEditable) return null;
    while (element.parentElement && element.parentElement.isContentEditable) element = element.parentElement;
    return element;
  }

  function maskEditor(editor) {
    var hide = mask(editor.textContent || '') !== (editor.textContent || '');
    if (hide && !dotted.has(editor)) {
      dotted.add(editor);
      editor.style.setProperty('-webkit-text-security', 'disc', 'important');
    } else if (!hide && dotted.has(editor)) {
      dotted.delete(editor);
      editor.style.removeProperty('-webkit-text-security');
    }
  }

  // `editors` collects the editors met, each checked once after the walk (a large editor has
  // thousands of text nodes, and checking it per node read its whole text each time).
  function maskNode(node, editors) {
    if (node.nodeType !== 3 || !node.nodeValue || !node.parentNode) return;
    if (SKIP[node.parentNode.nodeName]) return;
    // An editor's text is what the page sends or saves: never rewritten, drawn as dots instead.
    var editor = editorOf(node);
    if (editor) { if (editors) editors.add(editor); else maskEditor(editor); return; }
    var held = originals.get(node);
    var source = held && node.nodeValue === held.masked ? held.text : node.nodeValue;
    var masked = mask(source);
    if (masked === source) {
      if (held) originals.delete(node);
      return;
    }
    originals.set(node, { text: source, masked: masked });
    if (node.nodeValue !== masked) {
      writing = true;
      node.nodeValue = masked;
      writing = false;
    }
  }

  function maskField(field) {
    if (!field || (field.nodeName !== 'INPUT' && field.nodeName !== 'TEXTAREA')) return;
    if (field.type === 'password') return;
    var value = field.value || '';
    var hide = value !== '' && mask(value) !== value;
    if (hide && !dotted.has(field)) {
      dotted.add(field);
      field.style.setProperty('-webkit-text-security', 'disc', 'important');
    } else if (!hide && dotted.has(field)) {
      dotted.delete(field);
      field.style.removeProperty('-webkit-text-security');
    }
  }

  function walk(root, editors) {
    if (!root) return;
    var own = !editors;
    editors = editors || new Set();
    walkInto(root, editors);
    if (own) editors.forEach(maskEditor);
  }

  function walkInto(root, editors) {
    if (root.nodeType === 3) { maskNode(root, editors); return; }
    if (root.nodeType !== 1 && root.nodeType !== 9 && root.nodeType !== 11) return;
    if (root.nodeType === 1 && (root.nodeName === 'INPUT' || root.nodeName === 'TEXTAREA')) {
      maskField(root);
      return;
    }
    var walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    var node;
    while ((node = walker.nextNode())) maskNode(node, editors);
    if (root.querySelectorAll) {
      root.querySelectorAll('input, textarea').forEach(maskField);
    }
  }

  var observer = new MutationObserver(function (records) {
    if (writing) return;
    var editors = new Set();
    records.forEach(function (record) {
      if (record.type === 'characterData') maskNode(record.target, editors);
      record.addedNodes && record.addedNodes.forEach(function (node) { walk(node, editors); });
    });
    editors.forEach(maskEditor);
  });
  var onInput = function (event) {
    var editor = event.target && editorOf(event.target);
    if (editor) maskEditor(editor); else maskField(event.target);
  };

  function start() {
    walk(document.documentElement);
    observer.observe(document.documentElement, { childList: true, subtree: true, characterData: true });
    document.addEventListener('input', onInput, true);
  }

  function stop() {
    observer.disconnect();
    document.removeEventListener('input', onInput, true);
    writing = true;
    originals.forEach(function (held, node) {
      if (node.nodeValue === held.masked) node.nodeValue = held.text;
    });
    writing = false;
    originals.clear();
    dotted.forEach(function (field) { field.style.removeProperty('-webkit-text-security'); });
    dotted.clear();
    delete window.__gxBroadcastMask;
  }

  build(config.known);
  window.__gxBroadcastMask = {
    update: function (next) { build(next.known); walk(document.documentElement); },
    stop: stop,
  };
  start();
})(__GX_BROADCAST_CONFIG__);
