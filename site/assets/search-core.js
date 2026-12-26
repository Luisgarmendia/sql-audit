/* SQL Audit Platform — static docs search engine.
   Vanilla JS, no dependencies. Reads window.SQLAUDIT_SEARCH_INDEX.
   Exposes window.SQLAuditSearch = { normalize, search, suggestions }. */
(function (global) {
  "use strict";

  var STOPWORDS = {
    a: 1, al: 1, an: 1, and: 1, are: 1, as: 1, at: 1, be: 1, by: 1, can: 1,
    como: 1, con: 1, de: 1, del: 1, do: 1, does: 1, el: 1, en: 1, es: 1, esta: 1,
    este: 1, for: 1, from: 1, hago: 1, hacer: 1, how: 1, i: 1, in: 1, is: 1,
    it: 1, la: 1, las: 1, lo: 1, los: 1, me: 1, mi: 1, my: 1, no: 1, o: 1,
    of: 1, on: 1, or: 1, para: 1, por: 1, que: 1, se: 1, si: 1, su: 1, the: 1,
    to: 1, un: 1, una: 1, unes: 1, uno: 1, what: 1, y: 1, yo: 1
  };

  var SYNONYMS = {
    backup: ["copia", "respaldo", "copias", "respaldos", "restore", "restaurar"],
    backups: ["copias", "respaldos", "backup", "restore"],
    copia: ["backup", "respaldo", "copias"],
    copias: ["backup", "respaldos", "copia"],
    respaldo: ["backup", "copia", "restaurar"],
    respaldos: ["backup", "copias", "restaurar"],
    restaurar: ["restore", "backup", "recuperar"],
    restore: ["restaurar", "backup", "recuperar"],
    recuperar: ["restore", "restaurar", "backup"],
    sqlbackup: ["backup", "copia", "restore"],
    passphrase: ["passphrase", "contrasena", "backup", "copia"],
    contrasena: ["password", "passphrase", "credencial"],
    mfa: ["totp", "2fa", "autenticador", "codigo", "recuperacion", "recovery"],
    totp: ["mfa", "autenticador", "2fa", "codigo"],
    autenticador: ["mfa", "totp", "2fa"],
    recuperacion: ["recovery", "mfa", "codigo"],
    recovery: ["recuperacion", "mfa", "codigo"],
    ldap: ["ad", "directorio", "directory", "login", "sesion"],
    directorio: ["ldap", "directory", "active", "ad"],
    directory: ["ldap", "directorio", "ad"],
    login: ["ldap", "sesion", "acceso", "auth"],
    sesion: ["session", "sesiones", "login", "ldap"],
    sesiones: ["sessions", "session", "login", "ldap"],
    session: ["sesion", "sessions", "login"],
    sessions: ["sesiones", "session", "login"],
    token: ["tokens", "api", "bearer", "pat", "credencial"],
    tokens: ["token", "api", "bearer", "pat"],
    bearer: ["token", "tokens", "api"],
    pat: ["token", "tokens", "api"],
    credential: ["credencial", "token", "auth"],
    credencial: ["credential", "token", "auth"],
    alarma: ["alarm", "alerta", "incidente"],
    alarmas: ["alarms", "alerta", "incidentes"],
    alarm: ["alarma", "alertas", "incidente"],
    alarms: ["alarmas", "alertas", "incidentes"],
    alerta: ["alarma", "alarm", "incidente"],
    alertas: ["alarmas", "alarms", "incidentes"],
    incidente: ["incident", "alarma", "alarm"],
    incidentes: ["incidents", "alarmas", "alarms"],
    incident: ["incidente", "alarma", "alarm"],
    incidents: ["incidentes", "alarmas", "alarms"],
    mantenimiento: ["maintenance", "ventana", "alarms"],
    maintenance: ["mantenimiento", "ventana", "alarms"],
    evidencia: ["evidence", "firmada", "signed", "paquete"],
    evidencias: ["evidence", "firmada", "signed", "paquetes"],
    evidence: ["evidencia", "firmada", "signed", "package"],
    firmada: ["signed", "evidence", "evidencia", "firma"],
    firmado: ["signed", "evidence", "evidencia", "firma"],
    signed: ["firmada", "firmado", "evidence", "evidencia"],
    sello: ["seal", "seals", "integridad", "integrity"],
    sellos: ["seals", "seal", "integridad", "integrity"],
    seal: ["sello", "sellos", "integrity", "integridad"],
    seals: ["sellos", "sello", "integrity", "integridad"],
    integridad: ["integrity", "sello", "sellos", "evidencia"],
    integrity: ["integridad", "seal", "seals", "evidencia"],
    archivo: ["archive", "cold", "frio", "consult"],
    archive: ["archivo", "cold", "frio", "consult"],
    frio: ["cold", "archive", "archivo"],
    cold: ["frio", "archive", "archivo"],
    reporte: ["report", "informe", "informes"],
    reportes: ["reports", "informes"],
    informe: ["report", "reporte", "informes"],
    informes: ["reports", "reporte", "reportes"],
    report: ["reporte", "informe", "reports"],
    reports: ["informes", "reportes", "report"],
    pdf: ["report", "reportes", "export", "informe"],
    csv: ["report", "reportes", "export", "informe"],
    programado: ["scheduled", "schedule", "programados"],
    programados: ["scheduled", "schedule", "programado"],
    scheduled: ["programado", "programados", "schedule"],
    notificacion: ["notification", "notificaciones", "canal", "channels"],
    notificaciones: ["notifications", "notification", "canales", "channels"],
    notification: ["notificacion", "notificaciones", "channel", "channels"],
    notifications: ["notificaciones", "notification", "canales", "channels"],
    canal: ["channel", "canales", "notificacion", "notification"],
    canales: ["channels", "channel", "notificaciones", "notifications"],
    channel: ["canal", "channels", "notification"],
    channels: ["canales", "channel", "notifications"],
    correo: ["email", "mail", "smtp"],
    email: ["correo", "mail", "smtp"],
    mail: ["correo", "email", "smtp"],
    smtp: ["email", "correo", "mail", "notification"],
    slack: ["webhook", "teams", "channel", "canal"],
    teams: ["webhook", "slack", "channel", "canal"],
    webhook: ["slack", "teams", "channel", "canal"],
    agente: ["agent", "agents"],
    agentes: ["agents", "agent"],
    agent: ["agente", "agents"],
    agents: ["agentes", "agent"],
    instalar: ["install", "installer", "instalador", "setup"],
    install: ["instalar", "installer", "instalador", "setup"],
    instalador: ["installer", "install", "setup"],
    installer: ["instalador", "install", "setup"],
    windows: ["powershell", "installer", "install-windows"],
    linux: ["systemd", "agent", "agente", "install-linux"],
    powershell: ["windows", "installer", "powershell"],
    systemd: ["linux", "agent", "agente", "install-linux"],
    error: ["errors", "fallo", "problema", "troubleshooting"],
    errors: ["error", "fallo", "troubleshooting"],
    fallo: ["error", "falla", "problema", "troubleshooting"],
    falla: ["fallo", "error", "problema", "troubleshooting"],
    problema: ["error", "fallo", "troubleshooting", "problemas"],
    problemas: ["error", "fallos", "troubleshooting"],
    troubleshooting: ["error", "fallo", "problema", "operaciones"],
    conexion: ["connection", "connect", "conecta", "troubleshooting"],
    connection: ["conexion", "connect", "conecta", "troubleshooting"],
    conecta: ["conexion", "connection", "troubleshooting", "offline"],
    conectar: ["conecta", "conexion", "connection", "troubleshooting"],
    caido: ["offline", "down", "troubleshooting", "error"],
    offline: ["caido", "troubleshooting", "error", "agents-health"],
    lento: ["slow", "rendimiento", "performance", "timeout", "limits"],
    lenta: ["lento", "slow", "rendimiento", "performance"],
    slow: ["lento", "rendimiento", "performance", "limits"],
    rendimiento: ["performance", "lento", "memoria", "timeout", "limits"],
    performance: ["rendimiento", "lento", "memoria", "limits"],
    memoria: ["memory", "rendimiento", "performance", "restore", "limits"],
    memory: ["memoria", "rendimiento", "performance", "limits"],
    timeout: ["tiempo", "espera", "lento", "rendimiento", "scan_capped", "limits"],
    scan_capped: ["scan", "capped", "recorte", "ventana", "limits"],
    recorte: ["scan_capped", "ventana", "limite", "limits"],
    ventana: ["window", "scan_capped", "mantenimiento", "maintenance"],
    window: ["ventana", "scan_capped", "maintenance"],
    limite: ["limits", "limitacion", "limitaciones"],
    limites: ["limits", "limitacion", "limitaciones"],
    limit: ["limits", "limite", "limitacion"],
    limits: ["limites", "limitaciones", "limite"],
    api: ["http", "endpoint", "endpoints", "grpc", "json"],
    http: ["api", "endpoint", "endpoints", "https"],
    endpoint: ["api", "endpoints", "http", "route"],
    endpoints: ["api", "endpoint", "http", "routes"],
    grpc: ["api", "mtls", "agent", "agente"],
    json: ["api", "http", "endpoint"],
    config: ["configuracion", "ajustes", "settings", "flags"],
    configuracion: ["config", "ajustes", "settings", "flags"],
    ajustes: ["settings", "config", "configuracion"],
    settings: ["ajustes", "config", "configuracion"],
    flags: ["config", "variables", "env", "settings"],
    env: ["environment", "variables", "flags", "config"],
    environment: ["env", "variables", "config"],
    https: ["tls", "certificado", "certificate", "proxy"],
    tls: ["https", "mtls", "certificado", "certificate", "proxy"],
    certificado: ["tls", "https", "certificate", "ca"],
    certificate: ["certificado", "tls", "https", "ca"],
    proxy: ["https", "tls", "nginx", "hosts"],
    hosts: ["host", "dns", "proxy", "https"],
    dns: ["hosts", "proxy", "https", "tls"],
    escritorio: ["desktop", "gui", "consola", "console"],
    desktop: ["escritorio", "gui", "consola", "console"],
    gui: ["desktop", "escritorio", "consola"],
    tui: ["terminal", "consola", "panel", "sqlaudit-tui"],
    terminal: ["tui", "consola", "panel"],
    consola: ["console", "tui", "desktop", "web"],
    console: ["consola", "tui", "desktop"],
    auditoria: ["audit", "registro", "log"],
    audit: ["auditoria", "registro", "log"],
    registro: ["log", "auditoria", "audit"],
    log: ["registro", "auditoria", "logs"],
    logs: ["log", "registro", "auditoria"],
    evento: ["event", "eventos", "events"],
    eventos: ["events", "event", "eventos"],
    event: ["evento", "events"],
    events: ["eventos", "event"],
    filtro: ["filter", "filtros", "filters"],
    filtros: ["filters", "filter"],
    filter: ["filtro", "filters"],
    filters: ["filtros", "filter"],
    timeline: ["linea", "tiempo", "cronologia"],
    linea: ["timeline", "tiempo"],
    agrupado: ["grouped", "group", "agrupacion"],
    grouped: ["agrupado", "group"],
    inventario: ["inventory", "inventarios"],
    inventory: ["inventario", "inventarios"],
    tablas: ["tables", "table", "tabla"],
    tables: ["tablas", "table"],
    columnas: ["columns", "column"],
    columns: ["columnas", "column"],
    seguido: ["followed", "follow", "seguimiento"],
    followed: ["seguido", "follow", "seguimiento"],
    procedimiento: ["procedure", "procedimientos"],
    procedure: ["procedimiento", "procedimientos"],
    filas: ["rows", "rowcount", "row", "rowcounts"],
    rows: ["filas", "row", "rowcounts"],
    exclusion: ["exclusiones", "noise", "exclude"],
    exclusiones: ["exclusions", "noise", "exclude"],
    noise: ["ruido", "exclusion", "exclusiones"],
    ruido: ["noise", "exclusion", "exclusiones"],
    excluir: ["exclude", "exclusion", "noise"],
    dashboard: ["panel", "resumen", "overview"],
    panel: ["dashboard", "resumen", "overview"],
    resumen: ["overview", "dashboard", "panel"],
    overview: ["resumen", "dashboard", "panel"],
    salud: ["health", "estado", "agents-health"],
    health: ["salud", "estado", "agents-health"],
    seguridad: ["security", "secrets", "secretos"],
    security: ["seguridad", "secrets", "secretos"],
    secretos: ["secrets", "seguridad", "security"],
    secrets: ["secretos", "seguridad", "security"],
    privacidad: ["privacy", "security", "seguridad"],
    privacy: ["privacidad", "security", "seguridad"]
  };

  var CONCEPTS = [
    {
      terms: ["backup", "backups", "copia de seguridad", "copias de seguridad", "copia", "copias", "respaldo", "respaldos", "restaurar backup", "restore backup", "sqlbackup", "passphrase"],
      anchors: ["backups", "backup-manual", "backup-scheduled", "backup-restore", "backup-archive"],
      boost: 8
    },
    {
      terms: ["mfa", "totp", "2fa", "autenticador", "codigo de verificacion", "recovery code", "recovery codes", "codigos de recuperacion", "mfa reset", "mfa-reset"],
      anchors: ["security-mfa", "security-auth", "operations-troubleshooting", "faq"],
      boost: 10
    },
    {
      terms: ["ldap", "active directory", "directorio", "ad", "login", "inicio de sesion", "directory login", "ldap login"],
      anchors: ["security-ldap", "security-auth", "security-sessions", "security-mfa"],
      boost: 6
    },
    {
      terms: ["token", "tokens", "api token", "api tokens", "bearer", "pat", "sqlaudit_pat", "scoped api token", "token api"],
      anchors: ["security-api-tokens", "security-admin-token", "api", "security-auth"],
      boost: 9
    },
    {
      terms: ["alarma", "alarmas", "alarm", "alarms", "alerta", "alertas", "incidente", "incidentes", "incident", "maintenance", "mantenimiento", "catalogo de alarmas", "alarm catalog"],
      anchors: ["alarms", "alarms-rules", "alarms-catalog", "alarms-maintenance", "alarms-incidents"],
      boost: 8
    },
    {
      terms: ["evidencia", "evidencias", "evidence", "firmada", "firmado", "signed evidence", "paquete de evidencia", "evidence package", "sello", "sellos", "seal", "seals", "integridad", "integrity", "verify-evidence"],
      anchors: ["reports-evidence", "evidence-packages", "integrity-seals", "evidence-verify"],
      boost: 9
    },
    {
      terms: ["archivo", "archivo frio", "archivo en frio", "cold archive", "archive", "verify-archive", "verify archive", "consulta de archivo", "late archive"],
      anchors: ["backup-archive", "evidence-verify", "backups"],
      boost: 6
    },
    {
      terms: ["reporte", "reportes", "informe", "informes", "report", "reports", "pdf", "csv", "programado", "programados", "scheduled report", "risk report"],
      anchors: ["reports-evidence", "reports", "reports-scheduled"],
      boost: 7
    },
    {
      terms: ["notificacion", "notificaciones", "notification", "notifications", "correo", "email", "mail", "smtp", "slack", "teams", "webhook", "canal", "canales", "channel", "channels"],
      anchors: ["notifications", "notification-channels", "notification-deliveries", "notification-health"],
      boost: 8
    },
    {
      terms: ["agente", "agentes", "agent", "agents", "servidor", "sql server", "sqlserver", "instalar", "instalador", "install", "installer", "windows", "linux", "powershell", "systemd", "agent linux", "linux agent", "agente linux"],
      anchors: ["agents", "install-windows", "install-linux", "install-linux-agent", "agents-provision"],
      boost: 6
    },
    {
      terms: ["error", "errors", "fallo", "fallos", "problema", "problemas", "no conecta", "no me conecta", "no funciona", "cannot connect", "conecta", "conexion", "caido", "offline", "troubleshooting", "solucion de problemas"],
      anchors: ["operations-troubleshooting", "operations", "agents-health", "faq"],
      boost: 9
    },
    {
      terms: ["timeout", "tiempo de espera", "lento", "lenta", "memoria", "rendimiento", "performance", "slow", "scan_capped", "recorte", "limite", "limites", "limit", "limits"],
      anchors: ["audit-scan-capped", "limits", "limits-audit", "limits-ops", "operations-troubleshooting", "audit-log"],
      boost: 8
    },
    {
      terms: ["api", "http", "endpoint", "endpoints", "grpc", "routes", "rutas", "json"],
      anchors: ["api", "api-http", "api-grpc", "api-grouped", "api-cli"],
      boost: 6
    },
    {
      terms: ["configuracion", "config", "ajustes", "settings", "flags", "env", "variables de entorno", "environment", "puerto", "puertos", "tls", "https", "certificado", "certificate", "proxy", "dns", "hosts"],
      anchors: ["operations-config", "security-transport", "install-linux-tls", "limits-ops"],
      boost: 5
    },
    {
      terms: ["escritorio", "desktop", "gui", "gpui", "tui", "terminal", "consola", "console", "atajos", "shortcuts", "teclado", "keyboard"],
      anchors: ["operations-desktop", "operations-tui", "overview-consoles", "operations-agent-console"],
      boost: 6
    },
    {
      terms: ["auditoria", "audit log", "registro de auditoria", "registro", "log", "eventos", "events", "filtro", "filtros", "filter", "buscar", "search", "linea de tiempo", "timeline", "agrupado", "grouped", "sql"],
      anchors: ["audit-log", "audit-grouping", "audit-filters", "audit-timeline", "capabilities"],
      boost: 5
    },
    {
      terms: ["inventario", "inventory", "tablas", "tables", "columnas", "columns", "seguir", "followed", "procedimiento", "procedure", "row counts", "filas", "massread"],
      anchors: ["agents-inventory", "audit-rowcounts"],
      boost: 6
    },
    {
      terms: ["exclusion", "exclusiones", "noise", "ruido", "exclude", "excluir", "glob"],
      anchors: ["audit-noise"],
      boost: 7
    },
    {
      terms: ["dashboard", "panel", "atencion", "attention", "resumen", "overview", "salud", "health"],
      anchors: ["overview", "agents-health", "notification-health", "capabilities"],
      boost: 4
    },
    {
      terms: ["seguridad", "security", "secrets", "secretos", "master key", "clave maestra", "backup passphrase", "passphrase", "privacidad", "privacy"],
      anchors: ["security", "security-secrets", "security-data", "limits-security"],
      boost: 5
    }
  ];

  var SUGGESTIONS = [
    { label: "MFA", query: "MFA", lang: "en" },
    { label: "Backups", query: "backup", lang: "en" },
    { label: "Alarms", query: "alarms", lang: "en" },
    { label: "Linux agent", query: "linux agent", lang: "en" },
    { label: "API tokens", query: "api tokens", lang: "en" },
    { label: "Signed evidence", query: "evidence", lang: "en" },
    { label: "LDAP login", query: "ldap", lang: "en" },
    { label: "Troubleshooting", query: "no conecta", lang: "en" },
    { label: "Reports", query: "reports", lang: "en" },
    { label: "Cold archive", query: "cold archive", lang: "en" },
    { label: "MFA", query: "MFA", lang: "es" },
    { label: "Copias de seguridad", query: "copia de seguridad", lang: "es" },
    { label: "Alarmas", query: "alarmas", lang: "es" },
    { label: "Agente Linux", query: "agente linux", lang: "es" },
    { label: "Tokens API", query: "tokens api", lang: "es" },
    { label: "Evidencia firmada", query: "evidencia firmada", lang: "es" },
    { label: "Acceso LDAP", query: "ldap", lang: "es" },
    { label: "Solución de problemas", query: "no conecta", lang: "es" },
    { label: "Informes", query: "informes", lang: "es" },
    { label: "Archivo en frío", query: "archivo frio", lang: "es" }
  ];

  function normalize(value) {
    var s = value == null ? "" : String(value);
    if (s.normalize) {
      s = s.normalize("NFD").replace(/[\u0300-\u036f]/g, "");
    }
    return s.toLowerCase().replace(/[^a-z0-9]+/g, " ").replace(/\s+/g, " ").trim();
  }

  function tokenizeNormalized(norm) {
    if (!norm) return [];
    var parts = norm.split(" ");
    var out = [];
    for (var i = 0; i < parts.length; i++) {
      var p = parts[i];
      if (!p || STOPWORDS[p]) continue;
      out.push(p);
    }
    if (out.length === 0 && parts.length) {
      for (var j = 0; j < parts.length; j++) {
        if (parts[j]) out.push(parts[j]);
      }
    }
    return out;
  }

  function uniquePush(arr, seen, value) {
    if (!value || seen[value]) return;
    seen[value] = true;
    arr.push(value);
  }

  function expandTerms(tokens) {
    var terms = [];
    var seen = {};
    for (var i = 0; i < tokens.length; i++) {
      uniquePush(terms, seen, tokens[i]);
      var syns = SYNONYMS[tokens[i]];
      if (syns) {
        for (var j = 0; j < syns.length; j++) {
          uniquePush(terms, seen, syns[j]);
        }
      }
    }
    return { list: terms, seen: seen };
  }

  function containsPhrase(haystack, phrase) {
    if (!phrase) return false;
    return (" " + haystack + " ").indexOf(" " + phrase + " ") !== -1;
  }

  function isEditDistanceOne(a, b) {
    if (a === b) return true;
    var la = a.length, lb = b.length;
    if (Math.abs(la - lb) > 1) return false;
    var i = 0, j = 0, edits = 0;
    while (i < la && j < lb) {
      if (a[i] === b[j]) { i++; j++; continue; }
      edits++;
      if (edits > 1) return false;
      if (la > lb) i++;
      else if (lb > la) j++;
      else { i++; j++; }
    }
    if (i < la || j < lb) edits++;
    return edits <= 1;
  }

  function tokenMatch(queryToken, targetToken) {
    if (!queryToken || !targetToken) return 0;
    if (queryToken === targetToken) return 1;
    if (queryToken.length >= 2 && targetToken.indexOf(queryToken) === 0) return 0.8;
    if (targetToken.length >= 4 && queryToken.indexOf(targetToken) === 0) return 0.55;
    var stem = Math.min(queryToken.length, targetToken.length, 5);
    if (stem >= 4 && queryToken.slice(0, stem) === targetToken.slice(0, stem)) return 0.45;
    if (queryToken.length >= 5 && targetToken.length >= 5 && isEditDistanceOne(queryToken, targetToken)) return 0.4;
    return 0;
  }

  function fieldTokenScore(queryToken, fieldTokens) {
    var best = 0;
    for (var i = 0; i < fieldTokens.length; i++) {
      var m = tokenMatch(queryToken, fieldTokens[i]);
      if (m > best) best = m;
      if (best === 1) break;
    }
    return best;
  }

  function fieldPhraseScore(normPhrase, normField) {
    if (!normPhrase || normPhrase.length < 3) return 0;
    if (normField === normPhrase) return 1;
    if (normField.indexOf(normPhrase) !== -1) return 0.8;
    return 0;
  }

  function scoreEntry(entry, ctx, indexPos) {
    var titleN = entry._titleN || normalize(entry.title || "");
    var sectionN = entry._sectionN || normalize(entry.section || "");
    var anchorN = entry._anchorN || normalize(entry.anchor || "");
    var keywordsN = entry._keywordsN || normalize((entry.keywords || []).join(" "));
    var textN = entry._textN || normalize(entry.text || "");
    var entryTitleTokens = titleN ? titleN.split(" ") : [];
    var entrySectionTokens = sectionN ? sectionN.split(" ") : [];
    var entryKeywordTokens = keywordsN ? keywordsN.split(" ") : [];
    var entryAnchorTokens = anchorN ? anchorN.split(" ") : [];
    var entryBodyTokens = textN ? textN.split(" ") : [];
    var score = 0;
    var terms = ctx.terms;
    var tokens = ctx.tokens;

    for (var i = 0; i < terms.length; i++) {
      var term = terms[i];
      if (!term) continue;
      var weight = ctx.tokenWeight[term] || 0.45;
      var t = fieldTokenScore(term, entryTitleTokens);
      if (t) score += 12 * t * weight;
      var s = fieldTokenScore(term, entrySectionTokens);
      if (s) score += 4.5 * s * weight;
      var k = fieldTokenScore(term, entryKeywordTokens);
      if (k) score += 7 * k * weight;
      var a = fieldTokenScore(term, entryAnchorTokens);
      if (a) score += 3.5 * a * weight;
      var b = fieldTokenScore(term, entryBodyTokens);
      if (b) score += 2.4 * b * weight;
    }

    for (var p = 0; p < ctx.phrases.length; p++) {
      var ph = ctx.phrases[p];
      if (fieldPhraseScore(ph, titleN)) score += 14;
      if (fieldPhraseScore(ph, keywordsN)) score += 9;
      if (fieldPhraseScore(ph, textN)) score += 5;
    }

    for (var c = 0; c < CONCEPTS.length; c++) {
      var concept = CONCEPTS[c];
      if (!ctx.matchedConcepts[c]) continue;
      if (concept.anchors.indexOf(entry.anchor) !== -1) {
        score += concept.boost;
      } else {
        for (var ca = 0; ca < concept.anchors.length; ca++) {
          if (entry.anchor.indexOf(concept.anchors[ca] + "-") === 0) {
            score += concept.boost * 0.35;
            break;
          }
        }
      }
    }

    if (score <= 0) return 0;

    if (ctx.lang && entry.lang === ctx.lang) {
      score *= 1.16;
    }

    if (entry.anchor && ctx.rawNorm && entry.anchor === ctx.rawNorm.replace(/ /g, "-")) {
      score += 6;
    }

    var exactTokenHits = 0;
    for (var t2 = 0; t2 < tokens.length; t2++) {
      if (entryTitleTokens.indexOf(tokens[t2]) !== -1) exactTokenHits++;
    }
    if (tokens.length > 0 && exactTokenHits === tokens.length) score += 4;

    return score + (1 / (1000 + indexPos));
  }

  function makeSnippet(text, terms, tokens) {
    var source = text ? String(text) : "";
    if (source.length <= 190) return source;
    var trimmed = source.trim();
    var words = trimmed.split(/\s+/);
    var offset = 0;
    var hitOffset = -1;
    for (var i = 0; i < words.length; i++) {
      var word = words[i];
      var normWord = normalize(word);
      for (var j = 0; j < terms.length; j++) {
        var term = terms[j];
        if (!term) continue;
        if (normWord === term || (normWord.length >= 3 && term.length >= 3 && (normWord.indexOf(term) === 0 || term.indexOf(normWord) === 0))) {
          hitOffset = offset;
          break;
        }
      }
      if (hitOffset !== -1) break;
      offset += word.length + 1;
    }
    if (hitOffset === -1) {
      for (var k = 0; k < tokens.length; k++) {
        var found = trimmed.toLowerCase().indexOf(tokens[k]);
        if (found !== -1) { hitOffset = found; break; }
      }
    }
    if (hitOffset === -1) hitOffset = 0;
    var start = Math.max(0, hitOffset - 55);
    var end = Math.min(trimmed.length, hitOffset + 145);
    var snippet = trimmed.slice(start, end);
    if (start > 0) snippet = "…" + snippet;
    if (end < trimmed.length) snippet = snippet + "…";
    return snippet;
  }

  function matchConcepts(rawNorm, tokens, seen) {
    var matched = [];
    for (var i = 0; i < CONCEPTS.length; i++) {
      var concept = CONCEPTS[i];
      var hit = false;
      for (var j = 0; j < concept.terms.length; j++) {
        var term = normalize(concept.terms[j]);
        if (!term) continue;
        if (term.indexOf(" ") !== -1) {
          if (containsPhrase(rawNorm, term)) { hit = true; break; }
        } else if (seen[term] || tokens.indexOf(term) !== -1) {
          hit = true;
          break;
        }
      }
      matched.push(hit);
    }
    return matched;
  }

  function getIndex() {
    var idx = global.SQLAUDIT_SEARCH_INDEX;
    if (!idx && typeof window !== "undefined" && window.SQLAUDIT_SEARCH_INDEX) {
      idx = window.SQLAUDIT_SEARCH_INDEX;
    }
    return Array.isArray(idx) ? idx : [];
  }

  function search(query, opts) {
    opts = opts || {};
    var rawNorm = normalize(query);
    if (!rawNorm) return [];
    var tokens = tokenizeNormalized(rawNorm);
    if (!tokens.length) return [];
    var expanded = expandTerms(tokens);
    var seen = expanded.seen;
    var terms = expanded.list;
    var tokenWeight = {};
    for (var i = 0; i < tokens.length; i++) tokenWeight[tokens[i]] = 1;
    for (var j = 0; j < terms.length; j++) {
      if (!tokenWeight[terms[j]]) tokenWeight[terms[j]] = 0.45;
    }
    var phrases = [rawNorm];
    if (tokens.length > 1) phrases.push(tokens.join(" "));
    var ctx = {
      rawNorm: rawNorm,
      tokens: tokens,
      terms: terms,
      tokenWeight: tokenWeight,
      phrases: phrases,
      lang: opts.lang === "es" ? "es" : (opts.lang === "en" ? "en" : null),
      matchedConcepts: matchConcepts(rawNorm, tokens, seen)
    };
    var index = getIndex();
    var results = [];
    for (var n = 0; n < index.length; n++) {
      var entry = index[n];
      if (!entry || !entry.anchor) continue;
      var score = scoreEntry(entry, ctx, n);
      if (score <= 0) continue;
      var copy = {};
      for (var key in entry) {
        if (Object.prototype.hasOwnProperty.call(entry, key)) copy[key] = entry[key];
      }
      copy.score = Math.round(score * 100) / 100;
      copy.snippet = makeSnippet(entry.text || "", terms, tokens);
      results.push(copy);
    }
    results.sort(function (a, b) {
      if (b.score !== a.score) return b.score - a.score;
      return 0;
    });
    var limit = typeof opts.limit === "number" && opts.limit > 0 ? Math.min(Math.floor(opts.limit), 20) : 16;
    if (!ctx.lang) return results.slice(0, limit);
    var same = [];
    var other = [];
    for (var r = 0; r < results.length; r++) {
      if (results[r].lang === ctx.lang) same.push(results[r]);
      else other.push(results[r]);
    }
    var sameCap = Math.max(1, limit - 4);
    var sameTaken = same.slice(0, sameCap);
    var otherCap = limit - sameTaken.length;
    return sameTaken.concat(other.slice(0, otherCap)).slice(0, limit);
  }

  function suggestions(lang) {
    if (lang === "en" || lang === "es") {
      return SUGGESTIONS.filter(function (item) { return item.lang === lang; });
    }
    return SUGGESTIONS.slice();
  }

  var api = {
    normalize: normalize,
    tokenize: function (query) { return tokenizeNormalized(normalize(query)); },
    search: search,
    suggestions: suggestions
  };

  global.SQLAuditSearch = api;
  if (typeof module !== "undefined" && module.exports) {
    module.exports = api;
  }
})(typeof window !== "undefined" ? window : globalThis);
