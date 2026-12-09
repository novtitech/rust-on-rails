//! Grupos de worker (ADRs 0232 e 0233): `--worker nome=fila1,fila2` no `rors deploy k8s` e no
//! `rors generate systemd`. Cada grupo é um processo `worker --queues …` à parte; sem grupos, um
//! worker só, com as filas de `jobs.queues`.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

/// Um worker: o padrão (`<app>-worker`, filas de `jobs.queues`) ou um grupo
/// (`<app>-worker-<nome>`, `worker --queues …`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Worker {
    /// O nome do grupo; `None` no worker padrão.
    pub(crate) group: Option<String>,
    /// As filas do grupo; `None` no worker padrão (as de `jobs.queues`).
    pub(crate) queues: Option<Vec<String>>,
}

impl Worker {
    /// O worker padrão, com as filas de `jobs.queues`.
    pub(crate) fn default_worker() -> Self {
        Self { group: None, queues: None }
    }

    /// `worker` ou `worker-<nome>`: o sufixo do nome (Deployment, unidade) e o componente nos rótulos.
    pub(crate) fn component(&self) -> String {
        self.group.as_deref().map_or_else(|| "worker".to_owned(), |g| format!("worker-{g}"))
    }

    /// Os argumentos do binário: `worker` ou `worker --queues a,b`.
    pub(crate) fn command(&self) -> String {
        match &self.queues {
            Some(queues) => format!("worker --queues {}", queues.join(",")),
            None => "worker".to_owned(),
        }
    }
}

/// Limite de grupos: cada um é um processo (e, no Kubernetes, um `ScaledObject`) a mais.
pub(crate) const MAX_WORKERS: usize = 10;

/// `nome=fila1,fila2`: nome de até 20 caracteres (rótulo DNS) e filas pela regra do `rors-jobs`.
pub(crate) fn worker_group(spec: &str) -> Result<Worker> {
    let invalid = || {
        anyhow::anyhow!(
            "grupo de worker inválido `{spec}`: use `nome=fila1,fila2`, com o nome em minúsculas (até 20) e filas \
             com letras minúsculas, dígitos, `_` ou `-`, como `critico=critical`"
        )
    };
    let (name, list) = spec.split_once('=').ok_or_else(invalid)?;
    let name_ok = (1..=20).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    let queues: Vec<String> = list.split(',').map(str::to_owned).collect();
    let queues_ok = queues.iter().all(|q| {
        (1..=64).contains(&q.len())
            && q.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    });
    if !name_ok || !queues_ok {
        return Err(invalid());
    }
    Ok(Worker { group: Some(name.to_owned()), queues: Some(queues) })
}

/// Os workers: um por grupo, sem nome nem fila repetidos (duas fontes para a mesma fila
/// dividiriam a contagem do KEDA e a ordem de execução), ou o padrão.
pub(crate) fn workers(specs: &[String]) -> Result<Vec<Worker>> {
    if specs.is_empty() {
        return Ok(vec![Worker::default_worker()]);
    }
    if specs.len() > MAX_WORKERS {
        bail!("{} grupos de worker; o limite é {MAX_WORKERS}", specs.len());
    }
    let groups = specs.iter().map(|spec| worker_group(spec)).collect::<Result<Vec<_>>>()?;
    let mut names = std::collections::BTreeSet::new();
    let mut queues = std::collections::BTreeSet::new();
    for group in &groups {
        if !names.insert(group.group.clone()) {
            bail!("o grupo de worker `{}` aparece duas vezes", group.group.as_deref().unwrap_or_default());
        }
        for queue in group.queues.iter().flatten() {
            if !queues.insert(queue.clone()) {
                bail!("a fila `{queue}` está em dois grupos de worker: cada fila tem um grupo só");
            }
        }
    }
    Ok(groups)
}

/// Os grupos de worker das unidades `deploy/systemd/<app>-worker-<nome>.service` que o
/// `rors generate systemd --worker` gerou (ADR 0233), com as filas lidas do `ExecStart`. Sem
/// nenhuma, o worker padrão. O `--bootstrap` e o `rors deploy onprem` partem daqui para os
/// nomes exatos das unidades (sudoers sem curingas, `enable` e `restart`).
pub(crate) fn systemd_workers(root: &Path, app: &str) -> Result<Vec<Worker>> {
    let dir = root.join("deploy/systemd");
    let Ok(entries) = fs::read_dir(&dir) else { return Ok(vec![Worker::default_worker()]) };
    let prefix = format!("{app}-worker-");
    let mut specs = Vec::new();
    for entry in entries {
        let entry = entry.context("lendo deploy/systemd/")?;
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else { continue };
        let Some(group) = name.strip_prefix(&prefix).and_then(|rest| rest.strip_suffix(".service")) else {
            continue;
        };
        let meta = fs::symlink_metadata(entry.path()).with_context(|| format!("lendo deploy/systemd/{name}"))?;
        if !meta.is_file() {
            bail!("deploy/systemd/{name} não é um arquivo comum (link?): recusado");
        }
        let content = fs::read_to_string(entry.path()).with_context(|| format!("lendo deploy/systemd/{name}"))?;
        let queues = content
            .lines()
            .filter_map(|l| l.trim().strip_prefix("ExecStart="))
            .find_map(|exec| exec.rsplit_once(" worker --queues ").map(|(_, queues)| queues.trim()))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "deploy/systemd/{name} não tem `ExecStart=… worker --queues <filas>`: gere o grupo com \
                     `rors generate systemd --worker {group}=<filas>`"
                )
            })?;
        specs.push(format!("{group}={queues}"));
    }
    specs.sort();
    workers(&specs).context("grupos de worker de deploy/systemd/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_carry_the_group_queues() {
        assert_eq!(Worker::default_worker().command(), "worker");
        let group = worker_group("pagamentos=payments,refunds").unwrap();
        assert_eq!(group.command(), "worker --queues payments,refunds");
        assert_eq!(group.component(), "worker-pagamentos");
    }

    fn unit(dir: &Path, name: &str, exec: &str) {
        fs::create_dir_all(dir.join("deploy/systemd")).unwrap();
        fs::write(dir.join("deploy/systemd").join(name), format!("[Service]\nExecStart={exec}\n")).unwrap();
    }

    #[test]
    fn systemd_workers_reads_the_groups_from_the_units() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(systemd_workers(dir.path(), "loja").unwrap(), vec![Worker::default_worker()]);
        unit(dir.path(), "loja-worker.service", "/srv/loja/current/loja worker");
        assert_eq!(systemd_workers(dir.path(), "loja").unwrap(), vec![Worker::default_worker()]);
        unit(dir.path(), "loja-worker-pagamentos.service", "/srv/loja/current/loja worker --queues payments");
        unit(dir.path(), "loja-worker-emails.service", "/srv/loja/current/loja worker --queues mailers,default");
        unit(dir.path(), "outro-worker-x.service", "/srv/outro/current/outro worker --queues x");
        let found = systemd_workers(dir.path(), "loja").unwrap();
        assert_eq!(
            found,
            vec![worker_group("emails=mailers,default").unwrap(), worker_group("pagamentos=payments").unwrap(),]
        );
    }

    #[test]
    fn systemd_workers_refuses_units_it_cannot_trust() {
        let dir = tempfile::tempdir().unwrap();
        unit(dir.path(), "loja-worker-a.service", "/srv/loja/current/loja worker");
        let err = systemd_workers(dir.path(), "loja").unwrap_err().to_string();
        assert!(err.contains("worker --queues"), "{err}");

        let dir = tempfile::tempdir().unwrap();
        unit(dir.path(), "loja-worker-a.service", "/srv/loja/current/loja worker --queues x;rm");
        assert!(systemd_workers(dir.path(), "loja").is_err());

        let dir = tempfile::tempdir().unwrap();
        unit(dir.path(), "loja-worker-a.service", "/srv/loja/current/loja worker --queues x");
        unit(dir.path(), "loja-worker-b.service", "/srv/loja/current/loja worker --queues x");
        let err = format!("{:#}", systemd_workers(dir.path(), "loja").unwrap_err());
        assert!(err.contains("dois grupos"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn systemd_workers_refuses_links() {
        let dir = tempfile::tempdir().unwrap();
        unit(dir.path(), "alvo", "/srv/loja/current/loja worker --queues x");
        std::os::unix::fs::symlink(
            dir.path().join("deploy/systemd/alvo"),
            dir.path().join("deploy/systemd/loja-worker-a.service"),
        )
        .unwrap();
        let err = systemd_workers(dir.path(), "loja").unwrap_err().to_string();
        assert!(err.contains("não é um arquivo comum"), "{err}");
    }
}
