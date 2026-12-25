package rules

import (
	"fmt"
	"slices"
	"strings"

	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/store"
)

// Localized is a text in the two console languages.
type Localized struct {
	ES string `json:"es"`
	EN string `json:"en"`
}

// TemplateInput is a value a template accepts on preview and activation.
type TemplateInput struct {
	Name     string `json:"name"`
	Required bool   `json:"required"`
}

// How a template uses its account list.
const (
	accountsNone   = iota
	accountsOnly   // the rule watches the listed accounts
	accountsExcept // the rule watches every account but the listed ones
)

// Template is one recommended alarm. The catalog is code, versioned with the
// release: nothing is activated by itself, and an upgrade never changes the
// rules made from it.
type Template struct {
	ID          string
	Name        Localized
	Explanation Localized
	// Severity is catalog information; alarm rules have no severity.
	Severity string
	// Categories are the audit categories an instance must collect for the
	// template to see its events.
	Categories    []string
	Filter        store.AlarmFilter
	GroupBy       []string
	Threshold     int
	WindowSeconds int
	accounts      int
	// AfterFailures and OutsideSchedule are copied to the rule; nil when the
	// template has no such condition.
	AfterFailures   *store.AlarmFailures
	OutsideSchedule *store.AlarmSchedule
	FirstSeen       *store.AlarmFirstSeen
	RowsOver        *int
	Classified      *bool
}

// TemplateInputs are the adjustments made to a template. Nil and empty fields
// keep the template's value.
type TemplateInputs struct {
	Name              string   `json:"name"`
	Threshold         *int     `json:"threshold"`
	WindowSeconds     *int     `json:"window_seconds"`
	SilenceMinutes    int      `json:"silence_minutes"`
	Accounts          []string `json:"accounts"`
	ExcludePrincipals []string `json:"exclude_principals"`
	// AfterFailures and OutsideSchedule replace the template's whole object.
	AfterFailures   *store.AlarmFailures  `json:"after_failures"`
	OutsideSchedule *store.AlarmSchedule  `json:"outside_schedule"`
	FirstSeen       *store.AlarmFirstSeen `json:"first_seen"`
	RowsOver        *int                  `json:"rows_over"`
}

// excludable reports whether the template takes principals to leave out: only
// when its filter does not already select or exclude principals.
func (t Template) excludable() bool {
	return t.ID != "baseline" && t.ID != "classified" && t.Filter.Principal == nil && t.accounts == accountsNone
}

// Inputs lists what the template accepts.
func (t Template) Inputs() []TemplateInput {
	if t.ID == "baseline" || t.ID == "classified" {
		return []TemplateInput{}
	}
	out := []TemplateInput{{Name: "threshold"}, {Name: "window_seconds"}, {Name: "silence_minutes"}, {Name: "channel_ids"}}
	if t.accounts != accountsNone {
		out = append(out, TemplateInput{Name: "accounts", Required: true})
	}
	if t.AfterFailures != nil {
		out = append(out, TemplateInput{Name: "after_failures"})
	}
	if t.OutsideSchedule != nil {
		out = append(out, TemplateInput{Name: "outside_schedule"})
	}
	if t.FirstSeen != nil {
		out = append(out, TemplateInput{Name: "first_seen"})
	}
	if t.RowsOver != nil {
		out = append(out, TemplateInput{Name: "rows_over"})
	}
	if t.excludable() {
		out = append(out, TemplateInput{Name: "exclude_principals"})
	}
	return out
}

// Rule builds the alarm rule of the template with in applied, using Spanish
// for the default name. Failures wrap store.ErrInvalidAlarmRule; the store
// validates the rest of the rule.
func (t Template) Rule(in TemplateInputs) (store.AlarmRule, error) {
	return t.RuleLang(in, i18n.ES)
}

// RuleLang is Rule with the default name in lang when in.Name is empty.
func (t Template) RuleLang(in TemplateInputs, lang i18n.Lang) (store.AlarmRule, error) {
	invalid := func(format string, args ...any) (store.AlarmRule, error) {
		return store.AlarmRule{}, fmt.Errorf("%w: "+format, append([]any{store.ErrInvalidAlarmRule}, args...)...)
	}
	accounts, ok := trimmed(in.Accounts)
	if !ok {
		return invalid("accounts values must not be empty")
	}
	excluded, ok := trimmed(in.ExcludePrincipals)
	if !ok {
		return invalid("exclude_principals values must not be empty")
	}
	switch {
	case t.accounts != accountsNone && len(accounts) == 0:
		return invalid("accounts is required for template %s", t.ID)
	case t.accounts == accountsNone && len(accounts) > 0:
		return invalid("template %s does not take accounts", t.ID)
	case !t.excludable() && len(excluded) > 0:
		return invalid("template %s does not take exclude_principals", t.ID)
	case t.AfterFailures == nil && in.AfterFailures != nil:
		return invalid("template %s does not take after_failures", t.ID)
	case t.OutsideSchedule == nil && in.OutsideSchedule != nil:
		return invalid("template %s does not take outside_schedule", t.ID)
	case t.FirstSeen == nil && in.FirstSeen != nil:
		return invalid("template %s does not take first_seen", t.ID)
	case t.RowsOver == nil && in.RowsOver != nil:
		return invalid("template %s does not take rows_over", t.ID)
	}
	r := store.AlarmRule{
		Name: strings.TrimSpace(in.Name), Filter: t.Filter, GroupBy: slices.Clone(t.GroupBy),
		Threshold: t.Threshold, WindowSeconds: t.WindowSeconds, SilenceMinutes: in.SilenceMinutes,
		Enabled: true, TemplateID: t.ID,
		AfterFailures: t.AfterFailures, OutsideSchedule: t.OutsideSchedule,
		FirstSeen: t.FirstSeen, RowsOver: t.RowsOver, Classified: t.Classified,
	}
	if r.Name == "" {
		r.Name = i18n.Pick(lang, t.Name.ES, t.Name.EN)
	}
	if in.Threshold != nil {
		r.Threshold = *in.Threshold
	}
	if in.WindowSeconds != nil {
		r.WindowSeconds = *in.WindowSeconds
	}
	if in.AfterFailures != nil {
		r.AfterFailures = in.AfterFailures
	}
	if in.OutsideSchedule != nil {
		r.OutsideSchedule = in.OutsideSchedule
	}
	if in.FirstSeen != nil {
		r.FirstSeen = in.FirstSeen
	}
	if in.RowsOver != nil {
		r.RowsOver = in.RowsOver
	}
	switch {
	case t.accounts == accountsOnly:
		r.Filter.Principal = textOp(store.AlarmTextOp{In: accounts})
	case t.accounts == accountsExcept:
		r.Filter.Principal = textOp(store.AlarmTextOp{NotIn: accounts})
	case len(excluded) > 0:
		r.Filter.Principal = textOp(store.AlarmTextOp{NotIn: excluded})
	}
	return r, nil
}

func trimmed(values []string) ([]string, bool) {
	out := make([]string, 0, len(values))
	for _, v := range values {
		if v = strings.TrimSpace(v); v == "" {
			return nil, false
		}
		out = append(out, v)
	}
	return out, true
}

func textOp(op store.AlarmTextOp) *store.AlarmTextMatch {
	return &store.AlarmTextMatch{Ops: []store.AlarmTextOp{op}}
}

func oneOf(values ...string) *store.AlarmTextMatch {
	return textOp(store.AlarmTextOp{In: values})
}

func containsAny(values ...string) *store.AlarmTextMatch {
	return textOp(store.AlarmTextOp{ContainsAny: values})
}

// notBatchActions keeps templates whose statements can match batch text from
// firing on BATCH/RPC_COMPLETED rows (S5).
func notBatchActions() *store.AlarmTextMatch {
	return textOp(store.AlarmTextOp{NotIn: []string{
		store.ActionBatchCompleted, store.ActionSensitiveBatchCompleted, store.ActionRPCCompleted,
	}})
}

// FindTemplate returns the template with id.
func FindTemplate(id string) (Template, bool) {
	for _, t := range Catalog() {
		if t.ID == id {
			return t, true
		}
	}
	return Template{}, false
}

// Catalog returns the recommended alarms. Every call builds a new copy.
//
// Actions and categories are the agent's (agent-core sqlserver_map.rs): the
// category comes from action_id, not from the audit group that captured it, so
// a template may need two categories (the group's and the event's).
func Catalog() []Template {
	failed, succeeded := false, true
	by := func(fields ...string) []string { return fields }
	workingHours := store.WorkingHours()
	massRows := 10000
	// lateWindow is long so that events an agent delivers late are still seen.
	const window, lateWindow = 600, 3600
	return []Template{
		{
			ID:       "brute",
			Name:     Localized{"Fuerza bruta contra una cuenta", "Brute force against an account"},
			Severity: "high",
			Explanation: Localized{
				"Varios inicios de sesión fallidos de una misma cuenta en poco tiempo.",
				"Several failed logins of the same account in a short time.",
			},
			Categories: by("login"),
			Filter:     store.AlarmFilter{Action: "LOGIN_FAILED"},
			GroupBy:    by("principal"), Threshold: 5, WindowSeconds: window,
		},
		{
			ID:       "spray",
			Name:     Localized{"Intentos fallidos desde un mismo equipo", "Failed logins from one host"},
			Severity: "high",
			Explanation: Localized{
				"Muchos inicios de sesión fallidos desde un mismo equipo (password spraying). Cuenta intentos fallidos, no usuarios distintos.",
				"Many failed logins from one client host (password spraying). It counts failures, not distinct users.",
			},
			Categories: by("login"),
			Filter:     store.AlarmFilter{Action: "LOGIN_FAILED"},
			GroupBy:    by("client_host"), Threshold: 10, WindowSeconds: window,
		},
		{
			ID:       "sa",
			Name:     Localized{"Inicio de sesión con sa", "Login as sa"},
			Severity: "high",
			Explanation: Localized{
				"Alguien inició sesión con la cuenta sa.",
				"Someone logged in with the sa account.",
			},
			Categories: by("login"),
			Filter: store.AlarmFilter{Action: "LOGIN_SUCCEEDED", Success: &succeeded,
				Principal: &store.AlarmTextMatch{Value: "sa"}},
			GroupBy: by("instance_id", "client_host"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "xp",
			Name:     Localized{"Ejecución de xp_cmdshell", "xp_cmdshell execution"},
			Severity: "critical",
			Explanation: Localized{
				"Se ejecutó xp_cmdshell: comandos del sistema operativo desde SQL Server. Requiere la especificación de xp_cmdshell en master.",
				"xp_cmdshell was executed: operating system commands from SQL Server. Needs the xp_cmdshell audit specification in master.",
			},
			// EXECUTE is classified as dml
			Categories: by("dml"),
			Filter: store.AlarmFilter{Action: "EXECUTE",
				Object: textOp(store.AlarmTextOp{Suffix: ptr("xp_cmdshell")})},
			GroupBy: by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "sysadmin",
			Name:     Localized{"Alta en un rol privilegiado", "Member added to a privileged role"},
			Severity: "critical",
			Explanation: Localized{
				"Se agregó un miembro a sysadmin, securityadmin o db_owner.",
				"A member was added to sysadmin, securityadmin or db_owner.",
			},
			Categories: by("permission"),
			Filter: store.AlarmFilter{Action: "ADD_MEMBER", Success: &succeeded,
				Object: oneOf("sysadmin", "securityadmin", "db_owner")},
			GroupBy: by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "login",
			Name:     Localized{"Creación o cambio de un login", "Login created or altered"},
			Severity: "medium",
			Explanation: Localized{
				"Se ejecutó CREATE LOGIN o ALTER LOGIN. Los cambios de contraseña y los desbloqueos se ven con LOGIN_CHANGE_PASSWORD_GROUP, que el script server-spec actual agrega: en las instancias configuradas con un script anterior hay que volver a aplicar server-spec.",
				"CREATE LOGIN or ALTER LOGIN was executed. Password changes and unlocks are seen with LOGIN_CHANGE_PASSWORD_GROUP, which the current server-spec script adds: instances set up with an older script must re-apply server-spec.",
			},
			Categories: by("permission", "ddl"),
			Filter: store.AlarmFilter{
				Success: &succeeded,
				// SQL logins arrive as CREATE_OBJECT, like users and server roles
				ActionMatch: oneOf("CREATE_LOGIN", "CREATE_OBJECT", "ALTER_LOGIN", "ALTER_OBJECT",
					"CHANGE_PASSWORD", "CHANGE_OWN_PASSWORD", "RESET_PASSWORD", "RESET_OWN_PASSWORD",
					"DISABLE_LOGIN", "ENABLE_LOGIN", "LOGIN_NAME_CHANGE", "CHANGE_DEFAULT_DATABASE",
					"CHANGE_DEFAULT_LANGUAGE", "PASSWORD_POLICY", "PASSWORD_EXPIRATION",
					"MUST_CHANGE_PASSWORD", "UNLOCK_ACCOUNT"),
				// no fixed phrase: the statement keeps the spaces and comments as
				// typed. CREATE/ALTER USER and SERVER ROLE also mention logins.
				Statement: store.AllAlarmText(
					store.AlarmTextOp{Contains: ptr("login")},
					store.AlarmTextOp{ContainsAny: []string{"create", "alter"}},
					store.AlarmTextOp{NotContains: ptr(" user ")},
					store.AlarmTextOp{NotPrefix: ptr("create server")},
				),
			},
			GroupBy: by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "audit",
			Name:     Localized{"Cambio en la auditoría", "Audit altered or dropped"},
			Severity: "critical",
			Explanation: Localized{
				"Se modificó o eliminó una auditoría o su especificación.",
				"An audit or an audit specification was altered or dropped.",
			},
			Categories: by("admin", "ddl"),
			Filter: store.AlarmFilter{
				ActionMatch: oneOf("ALTER_OBJECT", "DROP_OBJECT"), Success: &succeeded,
				Statement: store.AllAlarmText(
					store.AlarmTextOp{Contains: ptr("audit")},
					store.AlarmTextOp{ContainsAny: []string{"server", "database"}},
					store.AlarmTextOp{NotContains: ptr("server role")},
				),
			},
			GroupBy: by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "drop",
			Name:     Localized{"Eliminación de tabla o base de datos", "Table or database dropped"},
			Severity: "high",
			Explanation: Localized{
				"Se ejecutó DROP TABLE o DROP DATABASE.",
				"DROP TABLE or DROP DATABASE was executed.",
			},
			Categories: by("ddl"),
			Filter:     store.AlarmFilter{ActionMatch: oneOf("DROP_TABLE", "DROP_DATABASE"), Success: &succeeded},
			GroupBy:    by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "ddl",
			Name:     Localized{"Ráfaga de cambios de estructura", "Burst of schema changes"},
			Severity: "medium",
			Explanation: Localized{
				"Muchas operaciones DDL de una misma cuenta en poco tiempo.",
				"Many DDL operations by the same account in a short time.",
			},
			Categories: by("ddl"),
			// creating an object in a schema also records ALTER_SCHEMA
			Filter: store.AlarmFilter{Category: "ddl",
				ActionMatch: textOp(store.AlarmTextOp{NotIn: []string{"ALTER_SCHEMA"}})},
			GroupBy: by("principal"), Threshold: 20, WindowSeconds: window,
		},
		{
			ID:       "config",
			Name:     Localized{"Cambio de configuración del servidor", "Server configuration change"},
			Severity: "high",
			Explanation: Localized{
				"Se ejecutó sp_configure o RECONFIGURE.",
				"sp_configure or RECONFIGURE was executed.",
			},
			Categories: by("admin"),
			Filter: store.AlarmFilter{Category: "admin", Success: &succeeded,
				Statement:   containsAny("sp_configure", "reconfigure"),
				ActionMatch: notBatchActions()},
			GroupBy: by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "restore",
			Name:     Localized{"Respaldo o restauración no autorizados", "Unauthorized backup or restore"},
			Severity: "high",
			Explanation: Localized{
				"Un respaldo o restauración hecho por una cuenta que no está en su lista de cuentas autorizadas.",
				"A backup or restore by an account outside your authorized list.",
			},
			Categories: by("admin"),
			Filter:     store.AlarmFilter{ActionMatch: oneOf("BACKUP", "BACKUP_LOG", "RESTORE")},
			GroupBy:    by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
			accounts: accountsExcept,
		},
		{
			ID:       "linked",
			Name:     Localized{"Servidor vinculado creado", "Linked server created"},
			Severity: "medium",
			Explanation: Localized{
				"Se creó un servidor vinculado con sp_addlinkedserver.",
				"A linked server was created with sp_addlinkedserver.",
			},
			Categories: by("admin", "ddl"),
			Filter: store.AlarmFilter{CategoryMatch: oneOf("ddl", "admin"), Success: &succeeded,
				ActionMatch: notBatchActions(),
				Statement:   textOp(store.AlarmTextOp{Contains: ptr("sp_addlinkedserver")})},
			GroupBy: by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "denied",
			Name:     Localized{"Muchas operaciones fallidas", "Many failed operations"},
			Severity: "medium",
			Explanation: Localized{
				"Muchas operaciones fallidas de una misma cuenta, incluidos inicios de sesión, en poco tiempo.",
				"Many failed operations by the same account, logins included, in a short time.",
			},
			Categories: []string{},
			Filter:     store.AlarmFilter{Success: &failed},
			GroupBy:    by("principal"), Threshold: 20, WindowSeconds: window,
		},
		{
			ID:       "ssms",
			Name:     Localized{"Cuenta de aplicación usando SSMS", "Application account using SSMS"},
			Severity: "medium",
			Explanation: Localized{
				"Una cuenta de aplicación de su lista inició sesión desde SQL Server Management Studio.",
				"An application account from your list logged in from SQL Server Management Studio.",
			},
			Categories: by("login"),
			Filter: store.AlarmFilter{Action: "LOGIN_SUCCEEDED",
				Application: textOp(store.AlarmTextOp{Contains: ptr("Management Studio")})},
			GroupBy: by("principal", "client_host"), Threshold: 1, WindowSeconds: window,
			accounts: accountsOnly,
		},
		{
			ID:       "bfok",
			Name:     Localized{"Inicio de sesión correcto tras varios fallos", "Successful login after several failures"},
			Severity: "critical",
			Explanation: Localized{
				"Una cuenta inició sesión desde un equipo después de varios intentos fallidos desde ese mismo equipo: puede ser una contraseña adivinada. Un inicio correcto consume los fallos anteriores.",
				"An account logged in from a host after several failed attempts from that same host: a password may have been guessed. A successful login uses up the failures before it.",
			},
			Categories: by("login"),
			Filter:     store.AlarmFilter{Category: "login", Action: "LOGIN_SUCCEEDED", Success: &succeeded},
			GroupBy:    by("principal", "client_host"), Threshold: 1, WindowSeconds: lateWindow,
			AfterFailures: &store.AlarmFailures{Count: 5, WindowSeconds: 300},
		},
		{
			ID:       "offhours",
			Name:     Localized{"Cambio de permisos fuera de horario", "Permission change outside working hours"},
			Severity: "high",
			Explanation: Localized{
				"Un cambio de permisos fuera del horario permitido, leído en la zona horaria de la plataforma.",
				"A permission change outside the allowed schedule, read in the platform time zone.",
			},
			Categories: by("permission"),
			Filter:     store.AlarmFilter{Category: "permission", Success: &succeeded},
			GroupBy:    by("principal", "instance_id"), Threshold: 1, WindowSeconds: lateWindow,
			OutsideSchedule: &workingHours,
		},
		{
			ID:       "newhost",
			Name:     Localized{"Primer acceso de una cuenta desde un equipo", "First login of an account from a host"},
			Severity: "medium",
			Explanation: Localized{
				"Una cuenta inició sesión desde un equipo desde el que nunca se la había visto. Al activarla aprende de los eventos guardados y, durante el periodo de aprendizaje, registra sin alertar. Si ya se vio a una cuenta entrar desde un equipo en un servidor, no se vuelve a avisar en otro.",
				"An account logged in from a host it had never been seen on. On activation it learns from the stored events and, during the learning period, records without alerting. An account already seen from a host on one server is not reported again on another.",
			},
			Categories: by("login"),
			Filter:     store.AlarmFilter{Category: "login", Action: "LOGIN_SUCCEEDED", Success: &succeeded},
			GroupBy:    by("principal", "client_host"), Threshold: 1, WindowSeconds: lateWindow,
			FirstSeen: &store.AlarmFirstSeen{LearningDays: 7},
		},
		{
			ID:       "massread",
			Name:     Localized{"Lectura o cambio masivo de filas", "Mass read or change of rows"},
			Severity: "high",
			Explanation: Localized{
				"Un lote o llamada RPC afectó o devolvió más filas que el límite. Los conteos se activan por base de datos (BATCH_COMPLETED_GROUP en la especificación de auditoría de esa base), que registra el texto completo de los lotes; cada lote cuenta una vez aunque esté dividido en varias filas.",
				"One batch or RPC call affected or returned more rows than the limit. Counts are enabled per database (BATCH_COMPLETED_GROUP in that database's audit specification), which records the full batch text; each batch counts once even when split across rows.",
			},
			// BATCH_COMPLETED arrives as admin, RPC_COMPLETED as dml
			Categories: by("admin", "dml"),
			Filter:     store.AlarmFilter{Success: &succeeded},
			GroupBy:    by("principal", "instance_id"), Threshold: 1, WindowSeconds: lateWindow,
			RowsOver: &massRows,
		},
		{
			ID:       "trustworthy",
			Name:     Localized{"Base de datos TRUSTWORTHY", "TRUSTWORTHY database"},
			Severity: "high",
			Explanation: Localized{
				"Se ejecutó ALTER DATABASE para activar o desactivar TRUSTWORTHY. La auditoría puede marcar como exitoso (succeeded=1) un intento que falló: el evento no prueba por sí solo que el cambio se aplicó.",
				"ALTER DATABASE was executed to turn TRUSTWORTHY on or off. The audit may record a failed attempt as succeeded (succeeded=1): the event alone does not prove the change was applied.",
			},
			Categories: by("ddl"),
			Filter: store.AlarmFilter{Category: "ddl", Action: "ALTER_DATABASE",
				Statement: containsAny("trustworthy")},
			GroupBy: by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "clr",
			Name:     Localized{"Ensamblado CLR con permisos peligrosos", "CLR assembly with dangerous permissions"},
			Severity: "critical",
			Explanation: Localized{
				"Intento de crear o modificar un ensamblado CLR con EXTERNAL_ACCESS o UNSAFE. Es un intento: la auditoría marca succeeded=1 incluso cuando la sentencia falló (por ejemplo, con clr strict security activado o sin el permiso), así que no prueba que el ensamblado se haya creado. Los ensamblados SAFE no se incluyen.",
				"Attempt to create or alter a CLR assembly with EXTERNAL_ACCESS or UNSAFE. It is an attempt: the audit marks succeeded=1 even when the statement failed (for example, with clr strict security enabled or without the permission), so it does not prove the assembly was created. SAFE assemblies are not included.",
			},
			Categories: by("admin"),
			Filter:     store.AlarmFilter{Category: "admin", ActionMatch: oneOf("EXTERNAL_ACCESS_ASSEMBLY", "UNSAFE_ASSEMBLY")},
			GroupBy:    by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "ownership",
			Name:     Localized{"Cambio de propietario de un objeto", "Object ownership change"},
			Severity: "high",
			Explanation: Localized{
				"Se ejecutó ALTER AUTHORIZATION o TAKE OWNERSHIP sobre un objeto. La auditoría puede marcar succeeded=1 en un intento fallido: no prueba por sí sola que el propietario cambió.",
				"ALTER AUTHORIZATION or TAKE OWNERSHIP was executed on an object. The audit may mark succeeded=1 on a failed attempt: it does not by itself prove the owner changed.",
			},
			Categories: by("permission"),
			Filter:     store.AlarmFilter{Category: "permission", Action: "TAKE_OWNERSHIP"},
			GroupBy:    by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "serverrole",
			Name:     Localized{"Cambio en un rol de servidor", "Server role membership change"},
			Severity: "high",
			Explanation: Localized{
				"Se agregó o quitó un miembro de un rol de servidor (ALTER SERVER ROLE). Los roles de base de datos (ALTER ROLE) no se incluyen. La auditoría puede marcar succeeded=1 en un intento fallido: no prueba por sí sola que la membresía cambió.",
				"A member was added to or dropped from a server role (ALTER SERVER ROLE). Database roles (ALTER ROLE) are not included. The audit may mark succeeded=1 on a failed attempt: it does not by itself prove the membership changed.",
			},
			Categories: by("permission"),
			Filter: store.AlarmFilter{Category: "permission", ActionMatch: oneOf("ADD_MEMBER", "DROP_MEMBER"),
				Statement: containsAny("server role")},
			GroupBy: by("principal", "instance_id"), Threshold: 1, WindowSeconds: window,
		},
		{
			ID:       "baseline",
			Name:     Localized{"Cambios de configuración y permisos del servidor", "Server configuration and permission changes"},
			Severity: "critical",
			Explanation: Localized{
				"La configuración, los permisos o los roles del servidor cambiaron entre instantáneas de la línea base. Cada cambio muestra el valor anterior y el posterior y, cuando se puede derivar, la sentencia T-SQL para revertirlo; la primera instantánea de una instancia no alerta. La auditoría puede marcar succeeded=1 en un intento fallido, así que el cambio no prueba por sí solo que se aplicó.",
				"Server configuration, permissions or role membership changed between baseline snapshots. Each change shows the before and after values and, when it can be derived safely, the T-SQL to roll it back; the first snapshot of an instance does not alert. The audit may mark succeeded=1 on a failed attempt, so a change alone does not prove it was applied.",
			},
			Categories: []string{},
			Filter:     store.AlarmFilter{},
			GroupBy:    by("instance_id"), Threshold: 1, WindowSeconds: lateWindow,
		},
		{
			ID:       "classified",
			Name:     Localized{"Acceso a datos clasificados", "Access to classified data"},
			Severity: "high",
			Explanation: Localized{
				"Se accedió a una tabla con columnas clasificadas (etiqueta de sensibilidad nativa) o con una etiqueta propia en tablas seguidas. Solo cuenta cuando el inventario conoce la tabla y su clasificación.",
				"A table with classified columns (native sensitivity label) or a platform label on a followed table was accessed. It only counts when the inventory knows the table and its classification.",
			},
			Categories: by("dml"),
			Filter:     store.AlarmFilter{Category: "dml", Success: &succeeded},
			GroupBy:    by("principal", "object_name", "instance_id"),
			Threshold:  1, WindowSeconds: lateWindow,
			Classified: &succeeded,
		},
	}
}

func ptr(s string) *string { return &s }
