package config

import "testing"

func TestLoad(t *testing.T) {
	env := func(m map[string]string) func(string) string { return func(k string) string { return m[k] } }
	tests := []struct {
		name    string
		args    []string
		env     map[string]string
		want    Config
		wantErr bool
	}{
		{"defaults", nil, nil, Config{GRPCAddr: "127.0.0.1:9443", DBPath: "controld.db", DataDir: "controld-data"}, false},
		{"env", nil, map[string]string{"CONTROLD_GRPC_ADDR": ":1", "CONTROLD_DB_PATH": "x.db"}, Config{GRPCAddr: ":1", DBPath: "x.db", DataDir: "controld-data"}, false},
		{"flags override env", []string{"--grpc-addr", ":2", "--db-path", "y.db"}, map[string]string{"CONTROLD_GRPC_ADDR": ":1"}, Config{GRPCAddr: ":2", DBPath: "y.db", DataDir: "controld-data"}, false},
		{"empty addr", []string{"--grpc-addr", ""}, nil, Config{}, true},
		{"unknown flag", []string{"--nope"}, nil, Config{}, true},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, err := Load(tt.args, env(tt.env))
			if (err != nil) != tt.wantErr {
				t.Fatalf("err = %v, wantErr %v", err, tt.wantErr)
			}
			if err == nil && got != tt.want {
				t.Fatalf("got %+v, want %+v", got, tt.want)
			}
		})
	}
}
