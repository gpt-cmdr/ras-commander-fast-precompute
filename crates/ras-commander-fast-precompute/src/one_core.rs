use crate::{Encoder, R, invalid};
use serde_json::Value;
use std::{fs, path::Path};

#[derive(Clone, Copy)]
pub(crate) enum CoreParameters {
    OneDimensional,
    Mesh,
    MeshAndPipes,
}

pub(crate) fn apply(
    encoder: &mut Encoder<'_>,
    schema: &mut Value,
    layout: CoreParameters,
) -> R<()> {
    let parameters = schema["groups"]
        .as_array_mut()
        .and_then(|groups| {
            groups
                .iter_mut()
                .find(|item| item["name"] == "/Plan Data/Plan Parameters")
        })
        .and_then(|group| group["attrs"].as_array_mut())
        .ok_or_else(|| invalid("missing plan parameters for single-core build"))?;
    let vectors: &[&str] = match layout {
        CoreParameters::OneDimensional => &[],
        CoreParameters::Mesh => &["2D Cores (per mesh)"],
        CoreParameters::MeshAndPipes => &["2D Cores (per mesh)", "PS Cores"],
    };
    for name in std::iter::once("1D Cores").chain(vectors.iter().copied()) {
        let attr = parameters
            .iter_mut()
            .find(|item| item["name"] == name)
            .ok_or_else(|| invalid(&format!("missing {name} for single-core build")))?;
        if name == "1D Cores" {
            if !attr["shape"].is_null() {
                return Err(invalid("expected scalar 1D Cores").into());
            }
            *attr = encoder.i32s(name, &[1], false)?;
        } else {
            let shape: Vec<usize> = serde_json::from_value(attr["shape"].clone())?;
            let [count] = shape.as_slice() else {
                return Err(invalid(&format!("expected vector for {name}")).into());
            };
            if *count == 0 {
                return Err(invalid(&format!("expected nonempty {name} vector")).into());
            }
            *attr = encoder.i32s(name, &vec![1; *count], true)?;
        }
    }
    Ok(())
}

pub(crate) fn stage_plan(source: &Path, destination: &Path) -> R<()> {
    let source = fs::read_to_string(source)?;
    let mut staged = String::with_capacity(source.len());
    for line in source.split_inclusive('\n') {
        if let Some((key @ ("UNET D1 Cores" | "UNET D2 Cores" | "PS Cores"), value)) =
            line.split_once('=')
        {
            let ending = &value[value.trim_end_matches(['\r', '\n']).len()..];
            staged.push_str(&format!("{key}= 1{ending}"));
        } else {
            staged.push_str(line);
        }
    }
    fs::write(destination, staged)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_scalar_and_vector_layout() -> R<()> {
        let dir = tempfile::tempdir()?;
        let mut encoder = Encoder {
            dir: dir.path(),
            next: 0,
        };
        let mut schema = json!({"groups": [
            {"name": "/Plan Data/Plan Parameters", "attrs": [
                {"name": "1D Cores", "shape": null}, {"name": "2D Cores (per mesh)", "shape": [3]},
                {"name": "Base Output Interval", "shape": null}
            ]}
        ]});
        apply(&mut encoder, &mut schema, CoreParameters::Mesh)?;
        let attrs = &schema["groups"][0]["attrs"];
        for (item, expected_shape, expected) in [
            (&attrs[0], Value::Null, vec![1, 0, 0, 0]),
            (&attrs[1], json!([3]), [1, 0, 0, 0].repeat(3)),
        ] {
            assert_eq!(item["shape"], expected_shape);
            assert_eq!(
                fs::read(dir.path().join(item["data"].as_str().unwrap()))?,
                expected
            );
        }
        assert_eq!(
            attrs[2],
            json!({"name": "Base Output Interval", "shape": null})
        );
        Ok(())
    }

    #[test]
    fn updates_pipe_core_vector_and_keeps_1d_only_parameters_scalar() -> R<()> {
        let dir = tempfile::tempdir()?;
        let mut encoder = Encoder {
            dir: dir.path(),
            next: 0,
        };
        let mut schema = json!({"groups": [
            {"name": "/Plan Data/Plan Parameters", "attrs": [
                {"name": "1D Cores", "shape": null}
            ]}
        ]});
        apply(&mut encoder, &mut schema, CoreParameters::OneDimensional)?;
        let attrs = schema["groups"][0]["attrs"].as_array_mut().unwrap();
        assert_eq!(attrs.len(), 1);
        assert!(attrs[0]["shape"].is_null());
        attrs.extend([
            json!({"name": "2D Cores (per mesh)", "shape": [2]}),
            json!({"name": "PS Cores", "shape": [1]}),
        ]);
        apply(&mut encoder, &mut schema, CoreParameters::MeshAndPipes)?;
        let pipes = &schema["groups"][0]["attrs"][2];
        assert_eq!(pipes["shape"], json!([1]));
        assert_eq!(
            fs::read(dir.path().join(pipes["data"].as_str().unwrap()))?,
            1_i32.to_le_bytes()
        );
        Ok(())
    }

    #[test]
    fn changes_all_authored_core_cards_and_preserves_line_endings() -> R<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("input.p06");
        let staged = dir.path().join("staged.p06");
        fs::write(
            &source,
            "UNET D1 Cores= 0 \r\nUNET D2 Cores=12\r\nOther= 0 \nUNET D2 Cores=9",
        )?;
        stage_plan(&source, &staged)?;
        assert_eq!(
            fs::read_to_string(&staged)?,
            "UNET D1 Cores= 1\r\nUNET D2 Cores= 1\r\nOther= 0 \nUNET D2 Cores= 1"
        );
        Ok(())
    }
}
