/* SQL Audit Platform — image lightbox for content screenshots and diagrams.
   Progressive enhancement: without JS every image renders normally.
   No dependencies, no external assets. Localized from document lang (en/es). */
(function () {
  'use strict';

  var LABELS = {
    en: {
      expandPrefix: 'Expand image: ',
      hint: 'Expand',
      fallbackAlt: 'Expanded image',
      close: 'Close image viewer',
      prev: 'Previous image',
      next: 'Next image',
      counter: function (current, total) { return current + ' / ' + total; }
    },
    es: {
      expandPrefix: 'Ampliar imagen: ',
      hint: 'Ampliar',
      fallbackAlt: 'Imagen ampliada',
      close: 'Cerrar visor de imágenes',
      prev: 'Imagen anterior',
      next: 'Imagen siguiente',
      counter: function (current, total) { return current + ' / ' + total; }
    }
  };

  function langLabels() {
    var lang = (document.documentElement.getAttribute('lang') || 'en').toLowerCase();
    return lang.indexOf('es') === 0 ? LABELS.es : LABELS.en;
  }

  function clean(value) {
    return (value || '').replace(/\s+/g, ' ').trim();
  }

  function ready(fn) {
    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', fn);
    } else {
      fn();
    }
  }

  function isExcluded(img) {
    if (!img || img.hasAttribute('data-no-lightbox')) {
      return true;
    }
    if (img.getAttribute('aria-hidden') === 'true' || img.getAttribute('role') === 'presentation') {
      return true;
    }
    var src = (img.getAttribute('src') || '').toLowerCase();
    if (!src || src.indexOf('data:') === 0) {
      return true;
    }
    if (/(^|\/)(mark|logo|favicon)[^/]*\.(svg|png|ico|webp)$/.test(src)) {
      return true;
    }
    if (img.closest && img.closest('.brand, .site-header, .site-footer, .docs-header, .docs-footer, .card-icon, .search-modal, [aria-hidden="true"]')) {
      return true;
    }
    return false;
  }

  function captionTextOf(figure) {
    var cap = figure ? figure.querySelector('figcaption') : null;
    if (!cap) {
      return '';
    }
    var strong = cap.querySelector('strong');
    if (strong) {
      var title = clean(strong.textContent);
      var full = clean(cap.textContent);
      var rest = full.indexOf(title) === 0 ? clean(full.slice(title.length)) : full;
      return rest ? title + ' \u2014 ' + rest : title;
    }
    return clean(cap.textContent);
  }

  function closeIcon() {
    return '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M6 6l12 12M18 6L6 18"/></svg>';
  }

  function arrowIcon(direction) {
    var path = direction === 'prev' ? 'M15 18l-6-6 6-6' : 'M9 18l6-6-6-6';
    return '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="' + path + '"/></svg>';
  }

  function buildOverlay(labels) {
    var overlay = document.createElement('div');
    overlay.className = 'lightbox';
    overlay.id = 'lightbox';
    overlay.hidden = true;
    overlay.innerHTML =
      '<div class="lightbox-backdrop" data-lightbox-backdrop></div>' +
      '<div class="lightbox-dialog" role="dialog" aria-modal="true" aria-labelledby="lightbox-caption" tabindex="-1">' +
        '<div class="lightbox-bar">' +
          '<span class="lightbox-counter" aria-live="polite" aria-atomic="true"></span>' +
          '<div class="lightbox-controls">' +
            '<button class="lightbox-btn lightbox-prev" type="button">' + arrowIcon('prev') + '</button>' +
            '<button class="lightbox-btn lightbox-next" type="button">' + arrowIcon('next') + '</button>' +
            '<button class="lightbox-btn lightbox-close" type="button">' + closeIcon() + '</button>' +
          '</div>' +
        '</div>' +
        '<div class="lightbox-stage">' +
          '<img class="lightbox-image" alt="" decoding="async">' +
        '</div>' +
        '<div class="lightbox-meta">' +
          '<div class="lightbox-caption" id="lightbox-caption" aria-live="polite" aria-atomic="true"></div>' +
          '<p class="lightbox-alt" id="lightbox-alt" hidden></p>' +
        '</div>' +
      '</div>';

    var dialog = overlay.querySelector('.lightbox-dialog');
    var closeBtn = overlay.querySelector('.lightbox-close');
    var prevBtn = overlay.querySelector('.lightbox-prev');
    var nextBtn = overlay.querySelector('.lightbox-next');
    if (dialog) {
      dialog.setAttribute('aria-labelledby', 'lightbox-caption');
    }
    if (closeBtn) {
      closeBtn.setAttribute('aria-label', labels.close);
    }
    if (prevBtn) {
      prevBtn.setAttribute('aria-label', labels.prev);
    }
    if (nextBtn) {
      nextBtn.setAttribute('aria-label', labels.next);
    }
    return overlay;
  }

  function init() {
    if (document.getElementById('lightbox')) {
      return;
    }
    var main = document.querySelector('main') || document.body;
    if (!main) {
      return;
    }

    var labels = langLabels();
    var images = main.querySelectorAll('img');
    var items = [];
    var i;

    for (i = 0; i < images.length; i += 1) {
      var img = images[i];
      if (isExcluded(img)) {
        continue;
      }
      var figure = img.closest ? img.closest('figure') : null;
      if (figure && figure.querySelectorAll('img').length !== 1) {
        figure = null;
      }
      var trigger;
      if (figure) {
        trigger = figure;
      } else {
        trigger = document.createElement('button');
        trigger.type = 'button';
        trigger.className = 'lightbox-trigger lightbox-trigger-button';
        if (img.parentNode) {
          img.parentNode.insertBefore(trigger, img);
          trigger.appendChild(img);
        }
      }

      var capElement = figure ? figure.querySelector('figcaption') : null;
      var alt = clean(img.getAttribute('alt') || '');
      var captionReadable = captionTextOf(figure);
      var triggerLabel = labels.expandPrefix + (alt || captionReadable || labels.fallbackAlt);

      trigger.classList.add('lightbox-trigger');
      trigger.setAttribute('role', 'button');
      trigger.setAttribute('tabindex', '0');
      trigger.setAttribute('aria-label', triggerLabel);
      trigger.setAttribute('aria-haspopup', 'dialog');
      trigger.setAttribute('data-zoom-label', labels.hint);

      items.push({
        trigger: trigger,
        img: img,
        src: img.getAttribute('src') || img.currentSrc || img.src,
        alt: alt,
        captionElement: capElement,
        captionReadable: captionReadable
      });
    }

    if (!items.length) {
      return;
    }

    var overlay = buildOverlay(labels);
    document.body.appendChild(overlay);

    var dialog = overlay.querySelector('.lightbox-dialog');
    var backdrop = overlay.querySelector('.lightbox-backdrop');
    var lightboxImg = overlay.querySelector('.lightbox-image');
    var captionEl = overlay.querySelector('.lightbox-caption');
    var altEl = overlay.querySelector('.lightbox-alt');
    var counterEl = overlay.querySelector('.lightbox-counter');
    var closeBtn = overlay.querySelector('.lightbox-close');
    var prevBtn = overlay.querySelector('.lightbox-prev');
    var nextBtn = overlay.querySelector('.lightbox-next');

    var current = 0;
    var isOpen = false;
    var openedFrom = null;
    var previousPaddingRight = null;

    function focusables() {
      var nodes = dialog.querySelectorAll('button:not([disabled]):not([hidden]), a[href], [tabindex]:not([tabindex="-1"])');
      var out = [];
      var k;
      for (k = 0; k < nodes.length; k += 1) {
        var node = nodes[k];
        if (node.closest && node.closest('[hidden]')) {
          continue;
        }
        if (node.getClientRects && node.getClientRects().length === 0) {
          continue;
        }
        out.push(node);
      }
      return out;
    }

    function lockScroll() {
      previousPaddingRight = document.body.style.paddingRight;
      var scrollbar = window.innerWidth - document.documentElement.clientWidth;
      if (scrollbar > 0) {
        document.body.style.paddingRight = scrollbar + 'px';
      }
      document.documentElement.classList.add('lightbox-open');
      document.body.classList.add('lightbox-open');
    }

    function unlockScroll() {
      document.documentElement.classList.remove('lightbox-open');
      document.body.classList.remove('lightbox-open');
      if (previousPaddingRight !== null) {
        document.body.style.paddingRight = previousPaddingRight;
        previousPaddingRight = null;
      }
    }

    function render(index) {
      if (!items.length) {
        return;
      }
      current = ((index % items.length) + items.length) % items.length;
      var item = items[current];
      var single = items.length < 2;

      lightboxImg.setAttribute('src', item.src);
      lightboxImg.setAttribute('alt', item.alt || item.captionReadable || labels.fallbackAlt);

      while (captionEl.firstChild) {
        captionEl.removeChild(captionEl.firstChild);
      }
      if (item.captionElement) {
        var captionClone = item.captionElement.cloneNode(true);
        while (captionClone.firstChild) {
          captionEl.appendChild(captionClone.firstChild);
        }
      } else {
        captionEl.textContent = item.alt || labels.fallbackAlt;
      }

      if (item.captionElement && item.alt && clean(item.captionElement.textContent) !== item.alt) {
        altEl.textContent = item.alt;
        altEl.hidden = false;
        dialog.setAttribute('aria-describedby', 'lightbox-alt');
      } else {
        altEl.textContent = '';
        altEl.hidden = true;
        dialog.removeAttribute('aria-describedby');
      }

      counterEl.textContent = labels.counter(current + 1, items.length);
      prevBtn.hidden = single;
      nextBtn.hidden = single;
      prevBtn.disabled = single;
      nextBtn.disabled = single;
    }

    function open(index, trigger) {
      if (isOpen) {
        render(index);
        return;
      }
      isOpen = true;
      openedFrom = trigger || items[index].trigger;
      render(index);
      overlay.hidden = false;
      overlay.classList.add('is-open');
      lockScroll();
      try {
        closeBtn.focus({ preventScroll: true });
      } catch (e) {
        try { closeBtn.focus(); } catch (err) { /* ignore */ }
      }
    }

    function close() {
      if (!isOpen) {
        return;
      }
      isOpen = false;
      overlay.hidden = true;
      overlay.classList.remove('is-open');
      unlockScroll();
      var target = openedFrom;
      openedFrom = null;
      if (target && target.isConnected && typeof target.focus === 'function') {
        try {
          target.focus({ preventScroll: true });
        } catch (e) {
          try { target.focus(); } catch (err) { /* ignore */ }
        }
      }
    }

    function trapFocus(event) {
      var nodes = focusables();
      if (!nodes.length) {
        event.preventDefault();
        return;
      }
      var first = nodes[0];
      var last = nodes[nodes.length - 1];
      if (!dialog.contains(document.activeElement)) {
        event.preventDefault();
        (event.shiftKey ? last : first).focus();
        return;
      }
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    }

    items.forEach(function (item, index) {
      item.trigger.addEventListener('click', function (event) {
        if (item.trigger.tagName !== 'BUTTON' && event.target && event.target.closest) {
          var interactive = event.target.closest('a, button, input, select, textarea, summary');
          if (interactive && interactive !== item.trigger) {
            return;
          }
        }
        open(index, item.trigger);
      });

      if (item.trigger.tagName !== 'BUTTON') {
        item.trigger.addEventListener('keydown', function (event) {
          if (event.target !== item.trigger || event.repeat) {
            return;
          }
          if (event.altKey || event.ctrlKey || event.metaKey) {
            return;
          }
          if (event.key === 'Enter' || event.key === ' ' || event.key === 'Spacebar') {
            event.preventDefault();
            open(index, item.trigger);
          }
        });
      }
    });

    overlay.addEventListener('click', function (event) {
      if (event.target === overlay || event.target === backdrop) {
        close();
      }
    });

    closeBtn.addEventListener('click', function () {
      close();
    });

    prevBtn.addEventListener('click', function () {
      render(current - 1);
    });

    nextBtn.addEventListener('click', function () {
      render(current + 1);
    });

    document.addEventListener('keydown', function (event) {
      if (!isOpen) {
        return;
      }
      var key = event.key;
      if (key === 'Escape' || key === 'Esc') {
        event.preventDefault();
        close();
        return;
      }
      if (key === 'ArrowLeft') {
        event.preventDefault();
        render(current - 1);
        return;
      }
      if (key === 'ArrowRight') {
        event.preventDefault();
        render(current + 1);
        return;
      }
      if (key === 'Tab') {
        trapFocus(event);
      }
    });

    window.addEventListener('hashchange', function () {
      if (isOpen) {
        close();
      }
    });

    window.addEventListener('popstate', function () {
      if (isOpen) {
        close();
      }
    });
  }

  ready(function () {
    try {
      init();
    } catch (e) {
      /* Progressive enhancement: leave images untouched if setup fails. */
    }
  });
})();
