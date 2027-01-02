# Migrations of hub-services

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.
Only this crate reads and writes these tables.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 31 | `0031_services.sql` | creates `service_clients`, `service_sign_ins`, `service_tools`, `service_allowed` | the sign-ins to the services, and what each of their tools may do |
| 33 | `0033_service_switches.sql` | creates `service_agents`, `service_projects` | the agents and projects each service is off or on for |
| 35 | `0035_service_apps.sql` | creates `service_apps` | the Client ID of the user's own app at a service that needs one |
| 38 | `0038_service_app_secret.sql` | changes `service_apps` | the client secret of that app, where the service needs one too |
| 48 | `0048_service_accounts.sql` | creates `service_accounts`, changes the seven others | the accounts of each service; the rows of the other tables belong to an account, not to a service |
