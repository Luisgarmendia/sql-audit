# Directory login (AD/LDAP first, SSO OIDC later)
Per-user login for web and desktop consoles; admin token kept for emergency/bootstrap.

## Specs
- S1 User request (verbatim): "deberia de ser capaz de poder tener inicio de serion SSO o enb su defecto AD como una segundo opcion"
- S2 Decision (user, 2026-12-16): "Primero AD/LDAP, SSO después" — phase 1 AD/LDAP, phase 2 OIDC SSO.

## Tasks
- T1 S2 controld: LDAP/LDAPS bind auth, sessions, group→role mapping (admin / read-only), settings in Ajustes — pending
- T2 S2 web + desktop login screens, user menu, logout — pending
- T3 S1 phase 2: OIDC (Entra ID / Okta / Google) — pending

## Log
- L1 "ok el punto 1 es muy importante, el 3 esta muy bien y deberia de ser capaz de poder tener inicio de serion SSO o enb su defecto AD como una segundo opcion  veo que es encesario tener una seccion de los log por agente, que yo pueda ver desde el panel o web los log del mismo agente para asi no tener que entrar a revisar solo que no sea una perdida de conexcion o algo por el estilo, y dime que funcionalidad principal no hace falta, a mira se me ocurrio una, por ejemplo yo deberia de poder ver a nivel bases de datos, hacer un seguimiento a una tabla especifica o hacer una clasificacion o algo por el estilo. aterrizemos la idea de eso de las tablas y vemos el flujo para que todo funcione"
- L2 Decision S2 answered via questionnaire.
