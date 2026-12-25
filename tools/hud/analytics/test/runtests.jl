# SPDX-License-Identifier: MPL-2.0

using GitvisorAnalytics
using Dates
using Test

using GitvisorAnalytics: CommitData, IssueData, PRData

day(n) = DateTime(2026, 1, 1) + Day(n)
pr(n, merged) = PRData(n, "t", isnothing(merged) ? "open" : "merged", day(0), merged, 5, 2, "a", ["b"])

commits = [CommitData("s$i", isodd(i) ? "a" : "b", day(5i), "m", i, 1) for i in 1:12]
issues = [
    IssueData(1, "t", "closed", day(0), day(2), ["bug"], "a"),
    IssueData(2, "t", "open", day(1), nothing, String[], "b"),
]

@testset "GitvisorAnalytics" begin
    @testset "commits" begin
        r = analyze_commits(commits)
        @test r[:total_commits] == 12
        @test r[:net_changes] == 78 - 12
        @test r[:size_stats].mean == 7.5
        @test r[:size_stats].max == 13
        @test isempty(analyze_commits(CommitData[]))
    end

    @testset "issues and pull requests" begin
        r = analyze_issues(issues)
        @test r[:avg_resolution_days] == 2.0
        @test r[:state_breakdown]["open"] == 1
        @test analyze_issues(issues[2:2])[:avg_resolution_days] === nothing
        @test analyze_prs([pr(1, day(1)), pr(2, nothing)])[:merge_rate] == 0.5
    end

    @testset "trends and heatmap" begin
        for granularity in (:daily, :weekly, :monthly)
            @test sum(contribution_trends(commits; granularity).commits) == 12
        end
        @test sum(activity_heatmap(commits)) == 12
    end

    @testset "team velocity counts every merge once" begin
        @test team_velocity([pr(1, day(1))])[:velocities] == [0, 0, 0, 1]
        # Merges on a sprint boundary belong to exactly one sprint.
        prs = [pr(i, day(14i)) for i in 1:4]
        @test team_velocity(prs)[:velocities] == [1, 1, 1, 1]
        @test team_velocity(PRData[])[:average] == 0.0
    end

    @testset "health score" begin
        r = repository_health_score(commits, issues, [pr(1, day(1))])
        @test 0 <= r[:overall] <= 1
        @test r[:components][:pr_velocity] == 1.0
    end

    @testset "SEO report" begin
        json = """{"repository":{"url":"https://example.org/r","forge":"github"},
          "scores":{"total":70,"max":100,"percentage":70,
            "categories":[{"name":"metadata","score":7,"max":10}]},
          "recommendations":["a","b","c","d"],"analyzed_at":"2026-01-02T03:04:05Z"}"""
        report = mktempdir() do dir
            path = joinpath(dir, "report.json")
            write(path, json)
            load_seo_report(path)
        end
        card = seo_score_card(report)
        @test card[:grade] == "B"
        @test length(card[:priority_recommendations]) == 3
        @test analyze_seo_trends([report])[:current_score] == 70
        @test (@test_logs (:warn,) load_seo_report("/nonexistent.json")) === nothing
    end
end
