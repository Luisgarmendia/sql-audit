package store

import (
	"context"
	"fmt"
	"time"
)

// InventoryTable is one table of a database inventory snapshot.
type InventoryTable struct {
	SchemaName string
	TableName  string
	Columns    []InventoryColumn
}

// InventoryColumn is one column of an inventory table. Native SQL Server
// classification fields are empty when the server does not provide them.
type InventoryColumn struct {
	Name                       string
	Ordinal                    int
	DataType                   string
	Nullable                   bool
	IsComputed                 bool
	SensitivityLabel           string
	SensitivityInformationType string
	SensitivityRank            string
}

// ReplaceInventory transactionally replaces the stored inventory snapshot for
// one database of an instance. Any error rolls back the whole replacement so
// the previous snapshot stays intact.
func (s *Store) ReplaceInventory(ctx context.Context, instanceID, databaseName string, tables []InventoryTable, updatedAt time.Time) error {
	if instanceID == "" {
		return fmt.Errorf("replace inventory: instance id must not be empty")
	}
	if databaseName == "" {
		return fmt.Errorf("replace inventory: database name must not be empty")
	}
	ts := updatedAt.UTC().Format(timeLayout)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("replace inventory %s/%s: %w", instanceID, databaseName, err)
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.ExecContext(ctx, `DELETE FROM inventory_columns
		WHERE instance_id = ? AND database_name = ?`, instanceID, databaseName); err != nil {
		return fmt.Errorf("clear inventory columns %s/%s: %w", instanceID, databaseName, err)
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM inventory_tables
		WHERE instance_id = ? AND database_name = ?`, instanceID, databaseName); err != nil {
		return fmt.Errorf("clear inventory tables %s/%s: %w", instanceID, databaseName, err)
	}
	tableStmt, err := tx.PrepareContext(ctx, `INSERT INTO inventory_tables
		(instance_id, database_name, schema_name, table_name, updated_at)
		VALUES (?, ?, ?, ?, ?)`)
	if err != nil {
		return fmt.Errorf("prepare inventory tables %s/%s: %w", instanceID, databaseName, err)
	}
	defer tableStmt.Close()
	columnStmt, err := tx.PrepareContext(ctx, `INSERT INTO inventory_columns
		(instance_id, database_name, schema_name, table_name, column_name, ordinal, data_type,
		 nullable, is_computed, sensitivity_label, sensitivity_information_type, sensitivity_rank)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`)
	if err != nil {
		return fmt.Errorf("prepare inventory columns %s/%s: %w", instanceID, databaseName, err)
	}
	defer columnStmt.Close()
	for _, table := range tables {
		if _, err := tableStmt.ExecContext(ctx, instanceID, databaseName, table.SchemaName, table.TableName, ts); err != nil {
			return fmt.Errorf("insert inventory table %s/%s.%s: %w", instanceID, databaseName, table.TableName, err)
		}
		for _, column := range table.Columns {
			if _, err := columnStmt.ExecContext(ctx, instanceID, databaseName, table.SchemaName, table.TableName,
				column.Name, column.Ordinal, column.DataType, column.Nullable, column.IsComputed,
				column.SensitivityLabel, column.SensitivityInformationType, column.SensitivityRank); err != nil {
				return fmt.Errorf("insert inventory column %s/%s.%s.%s: %w", instanceID, databaseName, table.TableName, column.Name, err)
			}
		}
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("replace inventory %s/%s: %w", instanceID, databaseName, err)
	}
	return nil
}

// InventoryDatabase summarizes the stored inventory of one database of an
// instance.
type InventoryDatabase struct {
	InstanceID   string
	DatabaseName string
	Tables       int
	Columns      int
	UpdatedAt    time.Time
}

// ListInventoryDatabases returns every database with a stored inventory
// snapshot and its table/column counts, ordered by instance and database.
func (s *Store) ListInventoryDatabases(ctx context.Context) ([]InventoryDatabase, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT t.instance_id, t.database_name, COUNT(*),
		(SELECT COUNT(*) FROM inventory_columns c
		 WHERE c.instance_id = t.instance_id AND c.database_name = t.database_name),
		MAX(t.updated_at)
		FROM inventory_tables t
		GROUP BY t.instance_id, t.database_name
		ORDER BY t.instance_id, t.database_name`)
	if err != nil {
		return nil, fmt.Errorf("list inventory databases: %w", err)
	}
	defer rows.Close()
	var out []InventoryDatabase
	for rows.Next() {
		var d InventoryDatabase
		var updated string
		if err := rows.Scan(&d.InstanceID, &d.DatabaseName, &d.Tables, &d.Columns, &updated); err != nil {
			return nil, fmt.Errorf("scan inventory database: %w", err)
		}
		if d.UpdatedAt, err = time.Parse(timeLayout, updated); err != nil {
			return nil, fmt.Errorf("parse inventory updated_at of %s/%s: %w", d.InstanceID, d.DatabaseName, err)
		}
		out = append(out, d)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate inventory databases: %w", err)
	}
	return out, nil
}

// InventoryTableExists reports whether the inventory snapshot of one database
// contains the table.
func (s *Store) InventoryTableExists(ctx context.Context, instanceID, databaseName, schemaName, tableName string) (bool, error) {
	var n int
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM inventory_tables
		WHERE instance_id = ? AND database_name = ? AND schema_name = ? AND table_name = ?`,
		instanceID, databaseName, schemaName, tableName).Scan(&n); err != nil {
		return false, fmt.Errorf("check inventory table %s/%s/%s.%s: %w", instanceID, databaseName, schemaName, tableName, err)
	}
	return n > 0, nil
}

// InventoryCounts returns the number of stored tables and columns for one
// database of an instance.
func (s *Store) InventoryCounts(ctx context.Context, instanceID, databaseName string) (tables, columns int, err error) {
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM inventory_tables
		WHERE instance_id = ? AND database_name = ?`, instanceID, databaseName).Scan(&tables); err != nil {
		return 0, 0, fmt.Errorf("count inventory tables %s/%s: %w", instanceID, databaseName, err)
	}
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM inventory_columns
		WHERE instance_id = ? AND database_name = ?`, instanceID, databaseName).Scan(&columns); err != nil {
		return 0, 0, fmt.Errorf("count inventory columns %s/%s: %w", instanceID, databaseName, err)
	}
	return tables, columns, nil
}

// InventoryTables returns the stored inventory tables of one database of an
// instance ordered by schema and table, with columns ordered by ordinal.
func (s *Store) InventoryTables(ctx context.Context, instanceID, databaseName string) ([]InventoryTable, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT schema_name, table_name FROM inventory_tables
		WHERE instance_id = ? AND database_name = ? ORDER BY schema_name, table_name`, instanceID, databaseName)
	if err != nil {
		return nil, fmt.Errorf("list inventory tables %s/%s: %w", instanceID, databaseName, err)
	}
	defer rows.Close()
	var tables []InventoryTable
	index := map[[2]string]int{}
	for rows.Next() {
		var t InventoryTable
		if err := rows.Scan(&t.SchemaName, &t.TableName); err != nil {
			return nil, fmt.Errorf("scan inventory table: %w", err)
		}
		index[[2]string{t.SchemaName, t.TableName}] = len(tables)
		tables = append(tables, t)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate inventory tables: %w", err)
	}
	columnRows, err := s.db.QueryContext(ctx, `SELECT schema_name, table_name, column_name, ordinal,
		data_type, nullable, is_computed, sensitivity_label, sensitivity_information_type,
		sensitivity_rank FROM inventory_columns
		WHERE instance_id = ? AND database_name = ?
		ORDER BY schema_name, table_name, ordinal, column_name`, instanceID, databaseName)
	if err != nil {
		return nil, fmt.Errorf("list inventory columns %s/%s: %w", instanceID, databaseName, err)
	}
	defer columnRows.Close()
	for columnRows.Next() {
		var schema, table string
		var c InventoryColumn
		if err := columnRows.Scan(&schema, &table, &c.Name, &c.Ordinal, &c.DataType,
			&c.Nullable, &c.IsComputed, &c.SensitivityLabel, &c.SensitivityInformationType,
			&c.SensitivityRank); err != nil {
			return nil, fmt.Errorf("scan inventory column: %w", err)
		}
		if i, ok := index[[2]string{schema, table}]; ok {
			tables[i].Columns = append(tables[i].Columns, c)
		}
	}
	if err := columnRows.Err(); err != nil {
		return nil, fmt.Errorf("iterate inventory columns: %w", err)
	}
	return tables, nil
}
