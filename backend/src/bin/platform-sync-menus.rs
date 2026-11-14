use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    if std::env::args_os().len() != 1 {
        eprintln!("用法：platform-sync-menus；通过 DATABASE_URL 指定已初始化的平台数据库");
        return ExitCode::FAILURE;
    }
    match saas_platform_backend::database::menu_catalog::run_sync_command().await {
        Ok(result) => {
            println!(
                "菜单同步完成：新增 {}，校正 {}，移除 {}，补齐平台超管授权 {}",
                result.created_menus,
                result.updated_menus,
                result.removed_menus,
                result.added_grants
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
