output "database_endpoint" {
  value       = aws_db_instance.this.endpoint
  description = "Host and port of the service's database."
}
