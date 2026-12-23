# Remote agent actions and complete database list

## Specs
- **S1 Restart from the console**: an administrator restarts an agent from web or desktop without entering the server. The order travels in the heartbeat reply, the agent exits and its service manager starts it again, as after a self-update.
- **S2 Read databases now**: the same path asks the agent to send its inventory immediately, without a restart.
- **S3 Honest state**: the console shows requested, received and done (the agent came back, with its new start time), or expired. An order not picked up in 10 minutes expires and is never executed late. One order runs once, also across restarts.
- **S4 Limits said clearly**: it needs the agent alive and connected. If the service is stopped or hung, or the agent is too old, the console says so and gives the exact command to run on that server.
- **S5 Safety**: admin only, confirmed, recorded with who and when. No free commands: only these two fixed actions. No restart loop is possible. No event is lost: the disk buffer and cursor survive.
- **S6 Every database is listed**: the agent reports all databases of the instance, including the ones it could not read, with the reason: no permission, offline, system, other error. The console shows them instead of hiding them, with what to do.
- **S7 Permissions script**: grants what the inventory needs on SQL Server 2022 and later (CONNECT ANY DATABASE, VIEW ANY DEFINITION), explained, idempotent; it never grants reading table data.

## Tasks
- [ ] T1 S1-S7 proto, server and agent - worker + verifier - commit:
- [ ] T2 web - worker - commit:
- [ ] T3 desktop - worker - commit:

## Log
- L1 User, with a screenshot of ZAMO-DEV-02 listing 8 databases, 5 with inventory: "porque me reporta tan poquitas base de datos"
- L2 Finding: the agent skips every database its login cannot enter and only writes it to its own log; the generated permission script does not grant that access on SQL Server 2022 and later.
- L3 User: "Deberia de ser capaz de reinicar el agente desde mi maquina o consola porque aveces nl puedo entrar al server"
