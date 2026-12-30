//! One-shot host for the upstream verifiers that clean their objects on exit.
//! The parent supplies a fresh scratch directory outside the source checkout
//! and publishes its contents only after successful termination.
#![forbid(unsafe_code)]

use pyo3::{
    exceptions::{PySystemExit, PyValueError},
    prelude::*,
    types::{PyCFunction, PyDict, PyList, PyTuple},
};
use std::{env, path::Path, process::ExitCode};

fn run(py: Python<'_>, args: &[String]) -> PyResult<()> {
    let [prefix, scratch, script, ..] = args else {
        return Err(PyValueError::new_err(
            "usage: paperlane-verifier <prefix> <scratchdir> <script> [args...]",
        ));
    };
    let script = Path::new(script).canonicalize()?;
    let scratch = Path::new(scratch).canonicalize()?;
    if !script.is_file() || !scratch.is_dir() || scratch.read_dir()?.next().is_some() {
        return Err(PyValueError::new_err(
            "expected an upstream script and an empty scratch directory",
        ));
    }
    let sys = py.import("sys")?;
    sys.setattr("dont_write_bytecode", true)?;
    // Embedded CPython may otherwise identify this Rust host as its own
    // interpreter, which would misroute verifier subprocesses and spawn.
    let interpreter = py.import("shutil")?.call_method1("which", ("python3",))?;
    if interpreter.is_none() {
        return Err(PyValueError::new_err("python3 is required on PATH"));
    }
    let executable = std::path::absolute(interpreter.extract::<String>()?)?;
    sys.setattr("executable", executable.as_os_str())?;
    sys.setattr("_base_executable", executable.as_os_str())?;
    let runpy = py.import("runpy")?;
    let tempfile = py.import("tempfile")?;
    let original = tempfile.getattr("TemporaryDirectory")?.unbind();
    let context = py.import("contextlib")?.getattr("nullcontext")?.unbind();
    let prefix = prefix.clone();
    let callback = PyCFunction::new_closure(
        py,
        Some(c"TemporaryDirectory"),
        None,
        move |args: &Bound<'_, PyTuple>,
              kwargs: Option<&Bound<'_, PyDict>>|
              -> PyResult<Py<PyAny>> {
            let py = args.py();
            let selected = if prefix == "@default" {
                args.is_empty() && kwargs.is_none_or(|kw| kw.is_empty())
            } else if let Some(kw) = kwargs
                && let Some(value) = kw.get_item("prefix")?
            {
                value.eq(&prefix)?
            } else {
                false
            };
            let directory = if selected {
                context.bind(py).call1((scratch.as_os_str(),))?
            } else {
                original.bind(py).call(args, kwargs)?
            };
            Ok(directory.unbind())
        },
    )?;
    tempfile.setattr("TemporaryDirectory", callback)?;
    let argv = PyList::new(py, &args[2..])?;
    argv.set_item(0, script.as_os_str())?;
    sys.setattr("argv", argv)?;
    // Embedded CPython has no '-c' entry to replace at the front of sys.path.
    let path = sys.getattr("path")?;
    path.cast::<PyList>()?
        .insert(0, script.parent().unwrap().as_os_str())?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("run_name", "__main__")?;
    runpy
        .getattr("run_path")?
        .call((script.as_os_str(),), Some(&kwargs))?;
    Ok(())
}

fn status(py: Python<'_>, result: PyResult<()>) -> u8 {
    let Err(err) = result else { return 0 };
    if err.is_instance_of::<PySystemExit>(py) {
        if let Ok(code) = err.value(py).getattr("code") {
            if code.is_none() {
                return 0;
            }
            if let Ok(n) = code.extract::<i64>() {
                return n as u8;
            }
            eprintln!("{code}");
        }
    } else {
        err.print(py);
    }
    1
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() < 3 {
        eprintln!("usage: paperlane-verifier <prefix> <scratchdir> <script> [args...]");
        return ExitCode::from(2);
    }
    Python::initialize();
    Python::attach(|py| {
        let mut code = status(py, run(py, &args));
        // This host runs one script and exits. PyO3 leaves the interpreter
        // initialized, so explicitly drain thread and interpreter exit hooks.
        for (module, method) in [("threading", "_shutdown"), ("atexit", "_run_exitfuncs")] {
            if let Err(err) = py.import(module).and_then(|m| m.call_method0(method)) {
                err.print(py);
                if code == 0 {
                    code = 1
                }
            }
        }
        for stream in ["stdout", "stderr"] {
            if let Err(err) = py
                .import("sys")
                .and_then(|sys| sys.getattr(stream))
                .and_then(|s| s.call_method0("flush"))
            {
                err.print(py);
                if code == 0 {
                    code = 120
                }
            }
        }
        ExitCode::from(code)
    })
}
