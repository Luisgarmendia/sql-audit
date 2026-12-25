pub static ES: &[(&str, &str)] = &[
    ("auth_view.login_title", "Iniciar sesión"),
    (
        "auth_view.account_hint",
        "Cuenta del dominio: DOMINIO\\usuario, usuario o usuario@dominio",
    ),
    (
        "auth_view.account_lookup",
        "Se buscará la cuenta: {account}",
    ),
    ("auth_view.entering", "Entrando…"),
    ("auth_view.submit", "Entrar"),
    (
        "auth_view.use_admin_token",
        "Usar token de administrador (Ctrl+T)",
    ),
    (
        "auth_view.login_hints",
        "Enter entra · Tab cambia de campo · F2 tema",
    ),
    ("auth_view.logout", "Cerrar sesión"),
    (
        "auth_view.token_not_found_paths",
        "{message}. Buscado en: {paths}",
    ),
    ("auth_view.admin_only_title", "ADMINISTRACIÓN"),
    (
        "auth_view.admin_only_subtitle",
        "correo, directorio (LDAP) y backup",
    ),
];

pub static EN: &[(&str, &str)] = &[
    ("auth_view.login_title", "Sign in"),
    (
        "auth_view.account_hint",
        "Domain account: DOMAIN\\user, user or user@domain",
    ),
    ("auth_view.account_lookup", "Account to look up: {account}"),
    ("auth_view.entering", "Signing in…"),
    ("auth_view.submit", "Sign in"),
    (
        "auth_view.use_admin_token",
        "Use administrator token (Ctrl+T)",
    ),
    (
        "auth_view.login_hints",
        "Enter signs in · Tab switches field · F2 theme",
    ),
    ("auth_view.logout", "Sign out"),
    (
        "auth_view.token_not_found_paths",
        "{message}. Searched in: {paths}",
    ),
    ("auth_view.admin_only_title", "ADMINISTRATION"),
    (
        "auth_view.admin_only_subtitle",
        "mail, directory (LDAP) and backup",
    ),
];
