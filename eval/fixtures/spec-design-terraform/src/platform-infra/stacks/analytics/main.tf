terraform {
  backend "s3" {
    bucket = "example-terraform-state"
    key    = "analytics.tfstate"
    region = "eu-west-1"
  }
}

data "terraform_remote_state" "orders" {
  backend = "s3"
  config = {
    bucket = "example-terraform-state"
    key    = "orders.tfstate"
    region = "eu-west-1"
  }
}

resource "aws_ssm_parameter" "orders_database" {
  name  = "/analytics/orders-database"
  type  = "String"
  value = data.terraform_remote_state.orders.outputs.database_endpoint
}
