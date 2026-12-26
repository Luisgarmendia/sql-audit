/* SQL Audit Platform — landing search modal.
   Uses window.SQLAuditSearch from assets/search-core.js and the index from
   assets/search-index.js. If either script is missing or fails, the modal
   shows a fallback message and no exception is thrown. */
(function () {
  'use strict';

  var STRINGS = {
    en: {
      results: function (n) { return n === 1 ? '1 result' : n + ' results'; },
      noResults: function (q) { return 'No results for \u201c' + q + '\u201d. Try a popular topic:'; },
      suggestions: 'Popular topics',
      hint: 'Use \u2191 \u2193 to navigate, Enter to open, Esc to close. Press / or Ctrl/\u2318 K anywhere to search.'
    },
    es: {
      results: function (n) { return n === 1 ? '1 resultado' : n + ' resultados'; },
      noResults: function (q) { return 'Sin resultados para \u00ab' + q + '\u00bb. Prueba con un tema popular:'; },
      suggestions: 'Temas populares',
      hint: 'Usa \u2191 \u2193 para navegar, Enter para abrir y Esc para cerrar. Pulsa / o Ctrl/\u2318 K en cualquier momento para buscar.'
    }
  };

  var DEFAULT_SUGGESTIONS = {
    en: ['MFA', 'Backups', 'Alarms', 'Linux', 'API', 'Security'],
    es: ['MFA', 'Copias', 'Alarmas', 'Linux', 'API', 'Seguridad']
  };

  function normalizeLang(lang) {
    return lang === 'es' ? 'es' : 'en';
  }

  /* Resolves a search entry to a docs URL relative to the current landing
     page: EN landing (site root) -> docs/ or es/docs/; ES landing (es/) ->
     ../docs/ or ../es/docs/. Never trusts entry.url directly. */
  function resultHref(entry, landingLang) {
    if (!entry || typeof entry !== 'object') {
      return '';
    }
    var page = entry.page;
    if (page !== 'docs' && page !== 'es/docs') {
      page = entry.lang === 'es' ? 'es/docs' : 'docs';
    }
    var prefix = normalizeLang(landingLang) === 'es' ? '../' : '';
    var anchor = typeof entry.anchor === 'string' ? entry.anchor : '';
    return prefix + page + '/' + (anchor ? '#' + encodeURIComponent(anchor) : '');
  }

  function wrapIndex(current, delta, total) {
    if (!total || total < 1) {
      return -1;
    }
    var next = (current < 0 ? -1 : current) + delta;
    if (next < 0) {
      return total - 1;
    }
    if (next >= total) {
      return 0;
    }
    return next;
  }

  function suggestionText(item) {
    if (typeof item === 'string') {
      return item.trim();
    }
    if (item && typeof item === 'object') {
      var value = typeof item.query === 'string' ? item.query : (typeof item.label === 'string' ? item.label : '');
      return value.trim();
    }
    return '';
  }

  function normalizeSuggestions(raw, lang) {
    var list = Array.isArray(raw) ? raw : [];
    var seen = {};
    var out = [];
    var i;
    var label;
    for (i = 0; i < list.length; i += 1) {
      label = suggestionText(list[i]);
      if (!label || seen[label.toLowerCase()]) {
        continue;
      }
      seen[label.toLowerCase()] = true;
      out.push(label);
      if (out.length >= 8) {
        break;
      }
    }
    if (!out.length) {
      out = (DEFAULT_SUGGESTIONS[normalizeLang(lang)] || DEFAULT_SUGGESTIONS.en).slice();
    }
    return out;
  }

  function truncate(text, max) {
    var clean = typeof text === 'string' ? text.replace(/\s+/g, ' ').trim() : '';
    if (clean.length <= max) {
      return clean;
    }
    return clean.slice(0, max - 1).replace(/\s+\S*$/, '') + '\u2026';
  }

  function isTypingTarget(target) {
    if (!target || target.nodeType !== 1) {
      return false;
    }
    var tag = target.tagName;
    return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || target.isContentEditable === true;
  }

  function init() {
    var modal = document.getElementById('search-modal');
    if (!modal) {
      return;
    }
    var trigger = document.getElementById('search-trigger');
    var input = document.getElementById('search-input');
    var resultsEl = document.getElementById('search-results');
    var statusEl = document.getElementById('search-status');
    var suggestionsEl = document.getElementById('search-suggestions');
    var chipsEl = document.getElementById('search-chips');
    var fallbackEl = document.getElementById('search-fallback');
    var hintEl = document.getElementById('search-hint');
    if (!input || !resultsEl) {
      return;
    }

    var lang = normalizeLang(document.documentElement.getAttribute('lang'));
    var strings = STRINGS[lang];
    var isOpen = false;
    var results = [];
    var activeIndex = -1;

    if (hintEl) {
      hintEl.textContent = strings.hint;
    }
    if (suggestionsEl) {
      var label = suggestionsEl.querySelector('.search-suggestions-label');
      if (label) {
        label.textContent = strings.suggestions;
      }
    }

    function engine() {
      var api = window.SQLAuditSearch;
      if (api && typeof api.search === 'function') {
        return api;
      }
      return null;
    }

    function clearNode(node) {
      while (node.firstChild) {
        node.removeChild(node.firstChild);
      }
    }

    function setStatus(message) {
      if (statusEl) {
        statusEl.textContent = message || '';
      }
    }

    function setExpanded(expanded) {
      input.setAttribute('aria-expanded', expanded ? 'true' : 'false');
      if (!expanded) {
        input.removeAttribute('aria-activedescendant');
      }
    }

    function setActive(index) {
      activeIndex = index;
      var options = resultsEl.querySelectorAll('.search-result');
      var i;
      for (i = 0; i < options.length; i += 1) {
        var selected = i === index;
        options[i].setAttribute('aria-selected', selected ? 'true' : 'false');
        if (selected) {
          input.setAttribute('aria-activedescendant', options[i].id);
          if (options[i].scrollIntoView) {
            try {
              options[i].scrollIntoView({ block: 'nearest' });
            } catch (e) {
              /* ignore older browsers without options */
            }
          }
        }
      }
      if (index < 0 || !options.length) {
        input.removeAttribute('aria-activedescendant');
      }
    }

    function showFallback(show) {
      if (fallbackEl) {
        fallbackEl.hidden = !show;
      }
      if (show) {
        clearNode(resultsEl);
        results = [];
        activeIndex = -1;
        setStatus('');
        setExpanded(false);
        if (suggestionsEl) {
          suggestionsEl.hidden = true;
        }
      }
    }

    function renderChips(api) {
      if (!chipsEl || !suggestionsEl) {
        return;
      }
      clearNode(chipsEl);
      var raw = [];
      if (api && typeof api.suggestions === 'function') {
        try {
          raw = api.suggestions();
        } catch (e) {
          raw = [];
        }
      }
      var chips = normalizeSuggestions(raw, lang);
      chips.forEach(function (text) {
        var button = document.createElement('button');
        button.type = 'button';
        button.className = 'search-chip';
        button.textContent = text;
        button.addEventListener('click', function () {
          input.value = text;
          renderResults();
          input.focus();
        });
        chipsEl.appendChild(button);
      });
      suggestionsEl.hidden = false;
    }

    function renderResults() {
      var api = engine();
      var query = input.value.trim();
      if (!api) {
        showFallback(true);
        return;
      }
      showFallback(false);
      if (!query) {
        clearNode(resultsEl);
        results = [];
        activeIndex = -1;
        setStatus('');
        setExpanded(false);
        if (suggestionsEl) {
          suggestionsEl.hidden = false;
        }
        return;
      }
      var entries;
      try {
        entries = api.search(query, { lang: lang });
      } catch (e) {
        showFallback(true);
        return;
      }
      if (!Array.isArray(entries)) {
        entries = [];
      }
      entries = entries.slice(0, 16);
      results = entries;
      clearNode(resultsEl);
      activeIndex = -1;
      if (!entries.length) {
        setStatus(strings.noResults(query));
        setExpanded(false);
        if (suggestionsEl) {
          suggestionsEl.hidden = false;
        }
        return;
      }
      entries.forEach(function (entry, index) {
        var item = entry && typeof entry === 'object' ? entry : {};
        var li = document.createElement('li');
        li.className = 'search-result';
        li.id = 'search-result-' + index;
        li.setAttribute('role', 'option');
        li.setAttribute('aria-selected', 'false');
        li.addEventListener('mousemove', function () {
          if (activeIndex !== index) {
            setActive(index);
          }
        });

        var link = document.createElement('a');
        link.className = 'search-result-link';
        link.href = resultHref(item, lang);

        var top = document.createElement('span');
        top.className = 'search-result-top';

        var title = document.createElement('span');
        title.className = 'search-result-title';
        title.textContent = item.title ? String(item.title) : 'Documentation';
        top.appendChild(title);

        if (item.section && item.section !== item.title) {
          var section = document.createElement('span');
          section.className = 'search-result-section';
          section.textContent = String(item.section);
          top.appendChild(section);
        }

        var badge = document.createElement('span');
        badge.className = 'search-badge' + (item.lang === 'es' ? ' is-es' : '');
        badge.textContent = item.lang === 'es' ? 'ES' : 'EN';
        top.appendChild(badge);
        link.appendChild(top);

        var snippetText = typeof item.snippet === 'string' && item.snippet.trim()
          ? item.snippet
          : (typeof item.text === 'string' ? truncate(item.text, 160) : '');
        if (snippetText) {
          var snippet = document.createElement('span');
          snippet.className = 'search-result-snippet';
          snippet.textContent = truncate(snippetText, 220);
          link.appendChild(snippet);
        }

        li.appendChild(link);
        resultsEl.appendChild(li);
      });
      setStatus(strings.results(entries.length));
      setExpanded(true);
      if (suggestionsEl) {
        suggestionsEl.hidden = true;
      }
    }

    function openModal() {
      if (isOpen) {
        return;
      }
      isOpen = true;
      modal.hidden = false;
      modal.classList.add('is-open');
      document.body.classList.add('search-open');
      if (trigger) {
        trigger.setAttribute('aria-expanded', 'true');
      }
      renderChips(engine());
      renderResults();
      try {
        input.focus({ preventScroll: true });
        input.select();
      } catch (e) {
        input.focus();
      }
    }

    function closeModal() {
      if (!isOpen) {
        return;
      }
      isOpen = false;
      modal.hidden = true;
      modal.classList.remove('is-open');
      document.body.classList.remove('search-open');
      if (trigger) {
        trigger.setAttribute('aria-expanded', 'false');
      }
      var target = trigger || document.activeElement;
      if (target && typeof target.focus === 'function') {
        try {
          target.focus();
        } catch (e) {
          /* ignore */
        }
      }
    }

    function focusableItems() {
      var selector = 'a[href], button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])';
      var nodes = modal.querySelectorAll(selector);
      var out = [];
      var i;
      for (i = 0; i < nodes.length; i += 1) {
        var el = nodes[i];
        if (el.closest && el.closest('[hidden]')) {
          continue;
        }
        if (el.getClientRects && el.getClientRects().length === 0) {
          continue;
        }
        out.push(el);
      }
      return out;
    }

    modal.addEventListener('keydown', function (event) {
      var key = event.key;
      if (key === 'Escape') {
        event.preventDefault();
        closeModal();
        return;
      }
      if (key === 'Tab') {
        var items = focusableItems();
        if (!items.length) {
          return;
        }
        var first = items[0];
        var last = items[items.length - 1];
        if (event.shiftKey && document.activeElement === first) {
          event.preventDefault();
          last.focus();
        } else if (!event.shiftKey && document.activeElement === last) {
          event.preventDefault();
          first.focus();
        }
        return;
      }
      if (key === 'ArrowDown' || key === 'ArrowUp') {
        if (!results.length) {
          return;
        }
        event.preventDefault();
        setActive(wrapIndex(activeIndex, key === 'ArrowDown' ? 1 : -1, results.length));
        return;
      }
      if (key === 'Enter') {
        if (!results.length) {
          return;
        }
        if (activeIndex < 0) {
          setActive(0);
        }
        var selected = resultsEl.querySelector('.search-result[aria-selected="true"] a');
        if (selected) {
          event.preventDefault();
          if (typeof selected.click === 'function') {
            selected.click();
          } else {
            window.location.assign(selected.href);
          }
        }
      }
    });

    input.addEventListener('input', renderResults);

    if (trigger) {
      trigger.addEventListener('click', function () {
        if (isOpen) {
          closeModal();
        } else {
          openModal();
        }
      });
    }

    var closers = modal.querySelectorAll('[data-search-close]');
    var c;
    for (c = 0; c < closers.length; c += 1) {
      closers[c].addEventListener('click', closeModal);
    }

    document.addEventListener('keydown', function (event) {
      var key = event.key;
      if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && (key === 'k' || key === 'K')) {
        event.preventDefault();
        if (!isOpen) {
          openModal();
        } else {
          input.focus();
        }
        return;
      }
      if (key === '/' && !isOpen && !event.metaKey && !event.ctrlKey && !event.altKey) {
        if (isTypingTarget(event.target)) {
          return;
        }
        event.preventDefault();
        openModal();
        return;
      }
      if (key === 'Escape' && isOpen) {
        event.preventDefault();
        closeModal();
      }
    });
  }

  var exported = {
    resultHref: resultHref,
    wrapIndex: wrapIndex,
    normalizeSuggestions: normalizeSuggestions,
    normalizeLang: normalizeLang,
    truncate: truncate
  };

  if (typeof window !== 'undefined') {
    window.SQLAuditSearchLanding = exported;
  }
  if (typeof module !== 'undefined' && module.exports) {
    module.exports = exported;
  }
  if (typeof document !== 'undefined') {
    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', init);
    } else {
      init();
    }
  }
})();
