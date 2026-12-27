variable "name" {
  type        = string
  description = "Service name, used as the prefix of every resource."
}

variable "subnet_ids" {
  type        = list(string)
  description = "Private subnets the database runs in."
}

variable "database_instance_class" {
  type        = string
  description = "Instance class of the service's database."
}
