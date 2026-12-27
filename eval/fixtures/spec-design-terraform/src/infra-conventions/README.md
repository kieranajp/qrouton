# Infrastructure conventions

Each stack owns one state file. Stacks read each other through `terraform_remote_state` outputs only.
