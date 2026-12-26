/* SQL Audit Platform — documentation page search UI.
   Uses window.SQLAuditSearch (search-core.js) + window.SQLAUDIT_SEARCH_INDEX.
   Accessible combobox/listbox, keyboard navigation, suggestion chips. */
(function () {
  "use strict";

  var LABELS = {
    en: {
      placeholder: "Search documentation…",
      searchLabel: "Search documentation",
      clear: "Clear search",
      suggestionsTitle: "Popular topics",
      resultsLabel: "Search results",
      results: function (n) { return n === 1 ? "1 result" : n + " results"; },
      noResults: function (q) { return "No results for \u201c" + q + "\u201d. Try a suggestion:"; }
    },
    es: {
      placeholder: "Buscar en la documentación…",
      searchLabel: "Buscar en la documentación",
      clear: "Limpiar búsqueda",
      suggestionsTitle: "Temas populares",
      resultsLabel: "Resultados de búsqueda",
      results: function (n) { return n === 1 ? "1 resultado" : n + " resultados"; },
      noResults: function (q) { return "No hay resultados para \u00ab" + q + "\u00bb. Prueba con una sugerencia:"; }
    }
  };

  function init() {
    var api = window.SQLAuditSearch;
    if (!api || typeof api.search !== "function") return;
    var root = document.querySelector("[data-search]");
    if (!root) return;
    var input = root.querySelector("[data-search-input]");
    var panel = root.querySelector("[data-search-panel]");
    var listbox = root.querySelector("[data-search-listbox]");
    var status = root.querySelector("[data-search-status]");
    var suggestionsBox = root.querySelector("[data-search-suggestions]");
    var clearButton = root.querySelector("[data-search-clear]");
    if (!input || !panel || !listbox || !status) return;

    var pageLang = document.documentElement.lang === "es" ? "es" : "en";
    var currentPage = pageLang === "es" ? "es/docs" : "docs";
    var labels = LABELS[pageLang] || LABELS.en;
    var results = [];
    var activeIndex = -1;
    var optionPrefix = "docs-search-option-";

    input.placeholder = labels.placeholder;
    input.setAttribute("aria-label", labels.searchLabel);
    input.setAttribute("role", "combobox");
    input.setAttribute("aria-autocomplete", "list");
    input.setAttribute("aria-expanded", "false");
    input.setAttribute("aria-controls", "docs-search-listbox");
    input.setAttribute("aria-haspopup", "listbox");
    input.setAttribute("autocomplete", "off");
    input.setAttribute("spellcheck", "false");
    listbox.setAttribute("aria-label", labels.resultsLabel);
    if (clearButton) clearButton.setAttribute("aria-label", labels.clear);

    var suggestionItems = api.suggestions(pageLang);
    if (!suggestionItems.length) suggestionItems = api.suggestions();

    function renderSuggestions() {
      if (!suggestionsBox) return;
      while (suggestionsBox.firstChild) suggestionsBox.removeChild(suggestionsBox.firstChild);
      var title = document.createElement("p");
      title.className = "search-suggestions-title";
      title.textContent = labels.suggestionsTitle;
      suggestionsBox.appendChild(title);
      var row = document.createElement("div");
      row.className = "search-chip-row";
      for (var i = 0; i < suggestionItems.length; i++) {
        var item = suggestionItems[i];
        var btn = document.createElement("button");
        btn.type = "button";
        btn.className = "search-chip";
        btn.textContent = item.label;
        btn.setAttribute("data-search-query", item.query);
        btn.addEventListener("click", function (event) {
          var query = event.currentTarget.getAttribute("data-search-query") || "";
          input.value = query;
          input.focus();
          runSearch(query);
          openPanel();
        });
        row.appendChild(btn);
      }
      suggestionsBox.appendChild(row);
    }

    function hrefFor(entry) {
      if (!entry || !entry.anchor) return "#";
      if (entry.page === currentPage) return "#" + entry.anchor;
      if (currentPage === "docs") return "../es/docs/#" + entry.anchor;
      return "../../docs/#" + entry.anchor;
    }

    function setActive(index) {
      var options = listbox.querySelectorAll('[role="option"]');
      if (!options.length) {
        activeIndex = -1;
        input.removeAttribute("aria-activedescendant");
        return;
      }
      if (index < 0) index = options.length - 1;
      if (index >= options.length) index = 0;
      activeIndex = index;
      for (var i = 0; i < options.length; i++) {
        var option = options[i];
        var isActive = i === activeIndex;
        option.classList.toggle("is-active", isActive);
        option.setAttribute("aria-selected", isActive ? "true" : "false");
        if (isActive) {
          input.setAttribute("aria-activedescendant", option.id);
          if (option.scrollIntoView) {
            try { option.scrollIntoView({ block: "nearest" }); } catch (err) { option.scrollIntoView(); }
          }
        }
      }
    }

    function clearResults() {
      results = [];
      activeIndex = -1;
      while (listbox.firstChild) listbox.removeChild(listbox.firstChild);
      input.removeAttribute("aria-activedescendant");
    }

    function renderResults(query) {
      clearResults();
      var normalizedQuery = query.replace(/^\s+|\s+$/g, "");
      if (!normalizedQuery) {
        status.textContent = "";
        status.hidden = true;
        listbox.hidden = true;
        if (suggestionsBox) suggestionsBox.hidden = false;
        if (clearButton) clearButton.hidden = true;
        return;
      }
      if (clearButton) clearButton.hidden = false;
      results = api.search(normalizedQuery, { lang: pageLang, limit: 16 });
      listbox.hidden = false;
      if (!results.length) {
        status.textContent = labels.noResults(normalizedQuery);
        status.hidden = false;
        if (suggestionsBox) suggestionsBox.hidden = false;
        return;
      }
      status.textContent = labels.results(results.length);
      status.hidden = false;
      if (suggestionsBox) suggestionsBox.hidden = true;

      for (var i = 0; i < results.length; i++) {
        var entry = results[i];
        var link = document.createElement("a");
        link.className = "search-result";
        link.id = optionPrefix + i;
        link.href = hrefFor(entry);
        link.setAttribute("role", "option");
        link.setAttribute("aria-selected", "false");
        link.setAttribute("tabindex", "-1");

        var head = document.createElement("span");
        head.className = "search-result-head";
        var title = document.createElement("span");
        title.className = "search-result-title";
        title.textContent = entry.title || entry.anchor || "";
        head.appendChild(title);
        link.appendChild(head);

        var meta = document.createElement("span");
        meta.className = "search-result-meta";
        var badge = document.createElement("span");
        badge.className = "search-lang-badge";
        badge.textContent = (entry.lang || "en").toUpperCase();
        meta.appendChild(badge);
        if (entry.section) {
          var section = document.createElement("span");
          section.textContent = entry.section;
          meta.appendChild(section);
        }
        link.appendChild(meta);

        var snippet = document.createElement("span");
        snippet.className = "search-result-snippet";
        snippet.textContent = entry.snippet || "";
        link.appendChild(snippet);

        link.addEventListener("click", function () {
          closePanel();
        });

        listbox.appendChild(link);
      }
    }

    function openPanel() {
      panel.hidden = false;
      input.setAttribute("aria-expanded", "true");
    }

    function closePanel() {
      panel.hidden = true;
      input.setAttribute("aria-expanded", "false");
      input.removeAttribute("aria-activedescendant");
      activeIndex = -1;
      var options = listbox.querySelectorAll('[role="option"]');
      for (var i = 0; i < options.length; i++) {
        options[i].classList.remove("is-active");
        options[i].setAttribute("aria-selected", "false");
      }
    }

    function runSearch(query) {
      renderResults(query);
      openPanel();
    }

    input.addEventListener("input", function () {
      runSearch(input.value);
    });

    input.addEventListener("focus", function () {
      if (!input.value) {
        renderResults("");
      }
      openPanel();
    });

    input.addEventListener("keydown", function (event) {
      var key = event.key;
      if (key === "ArrowDown") {
        event.preventDefault();
        if (panel.hidden) openPanel();
        if (results.length) setActive(activeIndex + 1);
      } else if (key === "ArrowUp") {
        event.preventDefault();
        if (panel.hidden) openPanel();
        if (results.length) setActive(activeIndex - 1);
      } else if (key === "Enter") {
        if (!panel.hidden && results.length) {
          event.preventDefault();
          var index = activeIndex >= 0 ? activeIndex : 0;
          var target = listbox.querySelector('[role="option"]:nth-child(' + (index + 1) + ')');
          if (target && target.href) {
            closePanel();
            window.location.href = target.href;
          }
        }
      } else if (key === "Escape") {
        if (!panel.hidden) {
          event.preventDefault();
          closePanel();
        } else if (input.value) {
          event.preventDefault();
          input.value = "";
          renderResults("");
        }
      }
    });

    if (clearButton) {
      clearButton.addEventListener("click", function () {
        input.value = "";
        renderResults("");
        openPanel();
        input.focus();
      });
    }

    listbox.addEventListener("mousedown", function (event) {
      // Keep focus on the combobox input so clicking a result never races
      // with the focusout handler that closes the panel.
      event.preventDefault();
    });

    document.addEventListener("pointerdown", function (event) {
      if (!root.contains(event.target)) closePanel();
    });

    root.addEventListener("focusout", function () {
      window.setTimeout(function () {
        if (!root.contains(document.activeElement)) closePanel();
      }, 0);
    });

    document.addEventListener("keydown", function (event) {
      if (event.key === "Escape" && !panel.hidden) closePanel();
    });

    panel.hidden = true;
    status.hidden = true;
    listbox.hidden = true;
    if (clearButton) clearButton.hidden = true;
    renderSuggestions();
    if (suggestionsBox) suggestionsBox.hidden = false;

    var initialQuery = "";
    try {
      var params = new URLSearchParams(window.location.search);
      initialQuery = params.get("q") || "";
    } catch (err) {
      initialQuery = "";
    }
    if (initialQuery) {
      input.value = initialQuery;
      runSearch(initialQuery);
    }
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }
})();
