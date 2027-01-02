// User-owned controller for handler 'list_customer_invoice_applications'.

use crate::handlers::list_customer_invoice_applications::{Request, Response};
use brrtrouter::typed::HttpJson;
use brrtrouter::typed::TypedHandlerRequest;
use brrtrouter_macros::handler;

#[allow(unused_imports)]
use crate::handlers::types::PaymentApplication;

#[handler(ListCustomerInvoiceApplicationsController)]
pub fn handle(_req: TypedHandlerRequest<Request>) -> HttpJson<Response> {
    HttpJson::ok(Response(vec![]))
}
