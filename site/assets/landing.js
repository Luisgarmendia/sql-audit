/* SQL Audit Platform — landing navigation, scroll progress and motion.
   Progressive enhancement: without JS or with prefers-reduced-motion, all
   content stays visible and static. No dependencies, no external assets. */
(function () {
  'use strict';

  var reduceQuery = typeof window.matchMedia === 'function'
    ? window.matchMedia('(prefers-reduced-motion: reduce)')
    : null;

  var parallaxItems = [];

  function prefersReducedMotion() {
    return !!(reduceQuery && reduceQuery.matches);
  }

  function ready(fn) {
    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', fn);
    } else {
      fn();
    }
  }

  function toArray(list) {
    return Array.prototype.slice.call(list);
  }

  function initNav() {
    var header = document.querySelector('.site-header');
    var toggle = document.querySelector('.nav-toggle');
    var nav = document.getElementById('site-nav');
    if (!header || !toggle || !nav) {
      return;
    }

    function isOpen() {
      return nav.classList.contains('is-open');
    }

    var isSpanish = (document.documentElement.getAttribute('lang') || 'en').toLowerCase().indexOf('es') === 0;
    var navLabels = isSpanish
      ? { open: 'Abrir menú de navegación', close: 'Cerrar menú de navegación' }
      : { open: 'Open navigation menu', close: 'Close navigation menu' };

    function setOpen(open) {
      if (open) {
        nav.classList.add('is-open');
      } else {
        nav.classList.remove('is-open');
      }
      toggle.setAttribute('aria-expanded', open ? 'true' : 'false');
      toggle.setAttribute('aria-label', open ? navLabels.close : navLabels.open);
    }

    document.documentElement.classList.add('js-nav');
    toggle.setAttribute('aria-label', navLabels.open);

    toggle.addEventListener('click', function () {
      setOpen(!isOpen());
    });

    nav.addEventListener('click', function (event) {
      var node = event.target;
      while (node && node !== nav) {
        if (node.tagName === 'A') {
          setOpen(false);
          return;
        }
        node = node.parentNode;
      }
    });

    document.addEventListener('keydown', function (event) {
      if ((event.key === 'Escape' || event.key === 'Esc') && isOpen()) {
        setOpen(false);
        if (typeof toggle.focus === 'function') {
          toggle.focus();
        }
      }
    });

    document.addEventListener('click', function (event) {
      if (!isOpen()) {
        return;
      }
      if (!header.contains(event.target)) {
        setOpen(false);
      }
    });

    window.addEventListener('resize', function () {
      if (window.innerWidth > 960 && isOpen()) {
        setOpen(false);
      }
    });
  }

  function initScrollState() {
    var header = document.querySelector('.site-header');
    var bar = document.querySelector('.scroll-progress-bar');
    var ticking = false;

    function update() {
      ticking = false;
      var doc = document.documentElement;
      var y = window.pageYOffset || doc.scrollTop || 0;

      if (header) {
        header.classList.toggle('is-scrolled', y > 8);
      }
      if (bar) {
        var viewport = window.innerHeight || doc.clientHeight || 0;
        var max = doc.scrollHeight - viewport;
        var progress = max > 0 ? y / max : 0;
        if (progress < 0) {
          progress = 0;
        }
        if (progress > 1) {
          progress = 1;
        }
        bar.style.transform = 'scaleX(' + progress.toFixed(4) + ')';
      }
    }

    function request() {
      if (!ticking) {
        ticking = true;
        window.requestAnimationFrame(update);
      }
    }

    window.addEventListener('scroll', request, { passive: true });
    window.addEventListener('resize', request);
    update();
  }

  function initReveal(items) {
    var groups = [];
    items.forEach(function (el) {
      var parent = el.parentNode;
      var group = null;
      var i;
      for (i = 0; i < groups.length; i += 1) {
        if (groups[i].parent === parent) {
          group = groups[i];
          break;
        }
      }
      if (!group) {
        group = { parent: parent, count: 0 };
        groups.push(group);
      }
      var delay = Math.min(group.count, 8) * 55;
      if (delay > 0) {
        el.style.setProperty('--reveal-delay', delay + 'ms');
      }
      group.count += 1;
    });

    if (!('IntersectionObserver' in window)) {
      items.forEach(function (el) {
        el.classList.add('is-revealed');
      });
      return;
    }

    var observer = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (entry.isIntersecting) {
          entry.target.classList.add('is-revealed');
          observer.unobserve(entry.target);
        }
      });
    }, { rootMargin: '0px 0px -6% 0px', threshold: 0.05 });

    items.forEach(function (el) {
      observer.observe(el);
    });

    /* Safety net: reveal anything already near the viewport if the observer
       callback was missed, so content can never stay hidden. */
    window.setTimeout(function () {
      var vh = window.innerHeight || document.documentElement.clientHeight || 0;
      items.forEach(function (el) {
        if (el.classList.contains('is-revealed')) {
          return;
        }
        var rect = el.getBoundingClientRect();
        if (rect.top < vh * 1.1 && rect.bottom > -40) {
          el.classList.add('is-revealed');
          observer.unobserve(el);
        }
      });
    }, 1500);
  }

  function initCardHighlight() {
    var cards = toArray(document.querySelectorAll('.card'));
    if (!cards.length) {
      return;
    }
    var finePointer = typeof window.matchMedia === 'function'
      ? window.matchMedia('(hover: hover) and (pointer: fine)').matches
      : false;
    if (!finePointer) {
      return;
    }

    cards.forEach(function (card) {
      var raf = 0;
      var px = 0;
      var py = 0;

      function apply() {
        raf = 0;
        card.style.setProperty('--mx', px + 'px');
        card.style.setProperty('--my', py + 'px');
      }

      card.addEventListener('pointermove', function (event) {
        var rect = card.getBoundingClientRect();
        px = Math.round(event.clientX - rect.left);
        py = Math.round(event.clientY - rect.top);
        if (!raf) {
          raf = window.requestAnimationFrame(apply);
        }
      });

      card.addEventListener('pointerleave', function () {
        if (raf) {
          window.cancelAnimationFrame(raf);
          raf = 0;
        }
        card.style.removeProperty('--mx');
        card.style.removeProperty('--my');
      });
    });
  }

  function clearParallax() {
    parallaxItems.forEach(function (el) {
      el.style.removeProperty('--parallax-y');
    });
  }

  function initParallax() {
    parallaxItems = toArray(document.querySelectorAll('[data-parallax]'));
    if (!parallaxItems.length) {
      return;
    }
    var ticking = false;

    function canRun() {
      return !prefersReducedMotion() && window.innerWidth > 760;
    }

    function documentTop(el) {
      var top = 0;
      var node = el;
      while (node) {
        top += node.offsetTop || 0;
        node = node.offsetParent;
      }
      return top;
    }

    function update() {
      ticking = false;
      if (!canRun()) {
        clearParallax();
        return;
      }
      var vh = window.innerHeight || document.documentElement.clientHeight || 0;
      var y = window.pageYOffset || document.documentElement.scrollTop || 0;
      parallaxItems.forEach(function (el) {
        var top = documentTop(el) - y;
        var height = el.offsetHeight || 0;
        if (top + height < -vh * 0.25 || top > vh * 1.25) {
          return;
        }
        var factor = parseFloat(el.getAttribute('data-parallax')) || 0.05;
        var center = top + height / 2;
        var offset = (center - vh / 2) * factor;
        if (offset > 26) {
          offset = 26;
        }
        if (offset < -26) {
          offset = -26;
        }
        el.style.setProperty('--parallax-y', offset.toFixed(1) + 'px');
      });
    }

    function request() {
      if (!ticking) {
        ticking = true;
        window.requestAnimationFrame(update);
      }
    }

    window.addEventListener('scroll', request, { passive: true });
    window.addEventListener('resize', request);
    update();
  }

  ready(function () {
    var revealItems = toArray(document.querySelectorAll('[data-reveal]'));

    try {
      initNav();
    } catch (e) {
      /* Navigation still works as a wrapping list without JS. */
    }
    try {
      initScrollState();
    } catch (e) {
      /* Scroll state is decorative. */
    }
    try {
      initCardHighlight();
    } catch (e) {
      /* Pointer highlight is decorative. */
    }
    try {
      initParallax();
    } catch (e) {
      clearParallax();
    }

    if (!prefersReducedMotion() && revealItems.length) {
      try {
        document.documentElement.classList.add('js-motion');
        initReveal(revealItems);
      } catch (e) {
        document.documentElement.classList.remove('js-motion');
        revealItems.forEach(function (el) {
          el.classList.add('is-revealed');
        });
      }
    } else {
      revealItems.forEach(function (el) {
        el.classList.add('is-revealed');
      });
    }

    if (reduceQuery) {
      var onChange = function () {
        if (prefersReducedMotion()) {
          document.documentElement.classList.remove('js-motion');
          revealItems.forEach(function (el) {
            el.classList.add('is-revealed');
          });
          clearParallax();
        }
      };
      if (reduceQuery.addEventListener) {
        reduceQuery.addEventListener('change', onChange);
      } else if (reduceQuery.addListener) {
        reduceQuery.addListener(onChange);
      }
    }
  });
})();
