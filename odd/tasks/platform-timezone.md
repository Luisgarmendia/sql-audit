# Platform time zone setting
One time zone for the whole platform, chosen by an administrator in Ajustes, used by every screen.
Builds on `odd/tasks/reports-hardening.md` (reports already accept `timezone`).

## Specs
- **S1 Setting**: an IANA zone stored in the existing `settings` table (no migration). Default `America/Tegucigalpa` when unset. Only admins change it; the change is recorded the way other settings changes are, if they are. An invalid name is rejected and nothing is stored.
- **S2 Reading it**: any signed-in user can read the zone. The answer includes its UTC offset periods covering retained data and at least one year ahead, so the desktop converts any time without a time-zone database.
- **S3 Server use**: a report, export or decisions request without `timezone` uses the setting. An explicit `timezone` still wins. Times in alarm and health notifications use the setting and name the zone. Stored data and existing JSON time fields stay in UTC.
- **S4 Web**: Ajustes has a "Zona horaria" control with a searchable list and the current time in that zone as confirmation. Agent logs, audit log, dashboard, alarms, incidents, health, tables and reports show times in it, with the zone visible. Exact UTC stays available in the event detail. Reports start from the setting and can still change it for one report. Date filters are read in the zone; saved URLs keep their instants.
- **S5 Desktop**: same control and same screens as S4, using the offset periods from S2. Against an older server it shows times as today, labelled UTC.
- **S6 Change takes effect** without restarting the server; open consoles pick it up on their next refresh.

## Tasks
- [x] T1 S1-S3, S6 server - worker - commit:
- [x] T2 S4 web - worker - commit:
- [x] T3 S5 desktop - worker - commit:
- [ ] T4 visual check and release

## Log
- L1 User, answering whether agent logs should also use Tegucigalpa time: "¿Paso también los logs de agentes a hora de Tegucigalpa? Hoy están en UTC esto deberia de ser de configuracion"
- L2 Decision (agent): read as one platform-wide setting rather than a per-screen option, applied to every screen so times never disagree.
- L3 Decision (agent): `GET /api/timezones` (any signed-in role) returns `[{"name","offset_seconds"}]` sorted by name, offset at the moment of the request, so both consoles offer the same searchable list and can show the current time of a zone before saving it.
