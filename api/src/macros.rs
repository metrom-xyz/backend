#[macro_export]
macro_rules! unwrap_res_or_return_http_response {
    ($ex:expr, $msg:literal, $status:expr) => {
        match $ex {
            Ok(res) => res,
            Err(err) => {
                tracing::error!(error = ?err, $msg);
                return Ok(Box::new(warp::reply::with_status(
                    warp::reply::reply(),
                    $status,
                )));
            }
        }
    };
}
