# Combined exclusions
For the version after 0.1.43.

## Specs
- **S1 Several conditions in one rule**: a rule holds any number of conditions (the only limit is what one SQL Server query accepts) over principal, database, action, object, client host, application and machine name; an event is excluded only when all of them match. Different rules keep adding up as today (any matching rule excludes). Existing rules are rules with one condition and behave exactly the same.
- **S2 Machine name**: `client_host` is the IP address; add the machine name SQL Server reports (`host_name`), which is what people mean by "la máquina". It is sent by the client program and can be forged, so the screen says it must not be the only condition for a trusted account.
- **S3 Agents**: all agents are updated together (development stage), so there is no per-agent compatibility handling or screen. Combined conditions travel in a new field, so an agent that does not know them ignores the rule instead of applying part of it.
- **S4 Preview**: before saving, how many recent events the combination would have hidden, per condition and together, with samples, and a warning when it hides failed logins, permission changes, audit changes or everything from an administrator account.
- **S5 From an event**: "Excluir..." on an event offers its values as checkboxes (user, database, machine, application, action, object), with user + database preselected instead of a single wide field.
- **S6 Safety**: excluded events are filtered only by the agent and are not stored in the platform, so they cannot be recovered in the platform; SQL Server still writes them to the `.sqlaudit` files. Who created or changed a rule and when is recorded. Alerts whose events a rule would hide are named before saving.

## Tasks
- [x] T1 S1-S4, S6 proto, server and agent - worker + verifier - commit:
- [x] T2 S4-S5 web - worker - commit:
- [x] T3 S4-S5 desktop - worker - commit:

## Log
- L1 User: "hay algo que no tenemos control que son las excluciones por el momento ahorita tenemos por ejemplo mira excluir po principal o accion o aplicacion pero no podemos exclir por ejemplo un usuario con la base de datos tal o del la maquina tal. entonces no podemos hacer excluciones convinadas dime es tan complejo eso?"
- L2 Finding: a rule is one field and one pattern (exclusion_rules, proto ExclusionRule, agent-core/src/exclusions.rs builds one SQL predicate per rule). ANDing several predicates is small; the care is in old agents, which would apply only the first condition and hide too much.
- L3 User, about old agents applying only part of a combined rule: "mira por ellos no te preocupes ahorita estamos en dev". S3 was reduced to that.
- L4 User, on which combinations: "puede ser exluciones por varios tipos que no este limitado a 2 o 3 sino n que cumpla todos los criterios". S1 states it.
