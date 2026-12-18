fn main() -> anyhow::Result<()> {
    agent_runtime::run(std::io::stdin().lock(), std::io::stdout().lock())
}
