terraform {
  backend "s3" {
    bucket = "example-terraform-state"
    key    = "orders.tfstate"
    region = "eu-west-1"
  }
}

data "terraform_remote_state" "network" {
  backend = "s3"
  config = {
    bucket = "example-terraform-state"
    key    = "network.tfstate"
    region = "eu-west-1"
  }
}

module "orders" {
  source                  = "../../modules/service"
  name                    = "orders"
  subnet_ids              = data.terraform_remote_state.network.outputs.private_subnet_ids
  database_instance_class = "db.r6g.large"
}

output "database_endpoint" {
  value = module.orders.database_endpoint
}
