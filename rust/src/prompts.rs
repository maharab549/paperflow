//! Prompts extracted verbatim from google-research/paper-orchestra.

pub const OUTLINE_SYSTEM: &str = include_str!("../prompts/outline_system.txt");
pub const SECTION_WRITING_SYSTEM: &str = include_str!("../prompts/section_writing_system.txt");
pub const LITERATURE_WRITER_SYSTEM: &str = include_str!("../prompts/literature_writer_system.txt");
pub const CONTENT_REFINEMENT_SYSTEM: &str = include_str!("../prompts/content_refinement_system.txt");
pub const REVIEWER_SYSTEM: &str = include_str!("../prompts/reviewer_system.txt");
pub const REVIEW_INSTRUCTIONS: &str = include_str!("../prompts/review_instructions.txt");
pub const META_REVIEWER_SYSTEM: &str = include_str!("../prompts/meta_reviewer_system.txt");
pub const DISCOVERY_SCHEMA: &str = include_str!("../prompts/discovery_schema.txt");
pub const FORMAT_REVIEW_HEAD: &str = include_str!("../prompts/format_review_head.txt");
pub const FORMAT_REVIEW_TAIL: &str = include_str!("../prompts/format_review_tail.txt");

pub const PLOT_PLANNER: &str = include_str!("../prompts/plot_planner.txt");
pub const DIAGRAM_PLANNER: &str = include_str!("../prompts/diagram_planner.txt");
pub const PLOT_STYLIST: &str = include_str!("../prompts/plot_stylist.txt");
pub const DIAGRAM_STYLIST: &str = include_str!("../prompts/diagram_stylist.txt");
pub const PLOT_CRITIC: &str = include_str!("../prompts/plot_critic.txt");
pub const DIAGRAM_CRITIC: &str = include_str!("../prompts/diagram_critic.txt");
pub const DIAGRAM_VISUALIZER: &str = include_str!("../prompts/diagram_visualizer.txt");

/// Replaces upstream's "write matplotlib code" step: the model emits a chart
/// specification that the native renderer (charts.rs) draws.
pub const CHART_SPEC_SYSTEM: &str = "You are an expert statistical plot illustrator. Convert detailed plot descriptions into a precise chart specification (JSON) that a rendering engine draws into a publication-quality figure.";

pub const CHART_SPEC_INSTRUCTIONS: &str = r##"Convert the following detailed description into a chart specification JSON. Use ONLY values stated in the description (never invent data). Do not put the figure caption or a figure title inside the chart.

Schema:
```json
{
  "layout": {"rows": 1, "cols": 1},
  "panels": [
    {
      "type": "bar | grouped_bar | stacked_bar | hbar | line | scatter | area | radar | heatmap",
      "title": "optional short panel title (only for multi-panel figures)",
      "x_label": "x axis label",
      "y_label": "y axis label",
      "categories": ["category labels for bar/hbar/categorical line x positions, radar axes, or heatmap columns"],
      "rows": ["heatmap row labels (heatmap only)"],
      "matrix": [[1.0, 2.0]],
      "series": [
        {
          "name": "legend label",
          "values": [1.0, 2.5, null],
          "x": [0.1, 0.2, 0.3],
          "errors": [0.1, 0.2, 0.1],
          "color": "#4C72B0",
          "dashed": false,
          "marker": "circle | square | triangle | diamond | none",
          "highlight": false
        }
      ],
      "y_range": [0, 100],
      "x_range": [0, 1],
      "log_x": false,
      "log_y": false,
      "legend": "upper right | upper left | lower right | lower left | upper middle | none",
      "value_labels": false,
      "value_format": "{:.1f}",
      "grid": true,
      "colormap": "blues | viridis | reds | greens | coolwarm",
      "annotate": true
    }
  ]
}
```
Rules:
- "values" align with "categories" (bar/hbar/stacked_bar/radar/categorical line). For numeric x axes give "x" explicitly per series (line/scatter/area).
- Use null for missing values. "errors" is optional (symmetric error bars).
- Use "highlight": true for the proposed method so it stands out.
- Multi-panel figures: set "layout" and add one entry per panel (row-major order).
- Choose clear, colorblind-safe HEX colors consistent with the description.

Output only the JSON inside a ```json block.

Detailed description:
"##;
